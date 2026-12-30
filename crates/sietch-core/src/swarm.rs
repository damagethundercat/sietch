use crate::{bridge::Backend, *};
use axum::{
    extract::{Query, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::time::{timeout_at, Instant};

type App = Arc<Backend>;
type Failure = (StatusCode, Json<Value>);
type Reply = Result<Json<Value>, Failure>;

// Default permits bridge writes but no automatic filesystem edits. Codex Auto
// approves commands in the workspace. Claude Auto has no workspace sandbox.
#[derive(PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Capability {
    Plan,
    Bridge,
    Edit,
    WorkspaceAuto,
    ClaudeAuto,
    Full,
}
fn capability(provider: AgentProvider, mode: AgentAccessMode) -> Capability {
    use AgentAccessMode::*;
    match mode {
        Plan => Capability::Plan,
        Default => Capability::Bridge,
        AcceptEdits => Capability::Edit,
        Auto => match provider {
            AgentProvider::Codex => Capability::WorkspaceAuto,
            AgentProvider::Claude => Capability::ClaudeAuto,
            AgentProvider::Antigravity | AgentProvider::Acp => Capability::Full,
        },
        FullAccess => Capability::Full,
    }
}
pub(crate) fn clamp(
    parent: &RunLogEntry,
    provider: AgentProvider,
    requested: AgentAccessMode,
) -> AgentAccessMode {
    use AgentAccessMode::*;
    let ceiling = capability(parent.provider, parent.access_mode.unwrap_or(Plan));
    [FullAccess, Auto, AcceptEdits, Default, Plan]
        .into_iter()
        .find(|&m| {
            capability(provider, m) <= ceiling
                && capability(provider, m) <= capability(provider, requested)
                && !(m == FullAccess && requested == Auto)
        })
        .unwrap_or(Plan)
}
fn allow_write(app: &App, id: &str) -> Result<(), Failure> {
    let runs = app.runs.lock().unwrap();
    let run = runs
        .get(id)
        .ok_or_else(|| failure(StatusCode::FORBIDDEN, "Inactive parent"))?;
    if run.log.access_mode == Some(AgentAccessMode::Plan) {
        return Err(failure(StatusCode::FORBIDDEN, "Plan mode is read-only"));
    }
    Ok(())
}
async fn require_enabled(
    State(app): State<App>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Result<axum::response::Response, Failure> {
    if app.settings.config().map_err(bad)?.harness.delegation == settings::DelegationMode::Off {
        return Err(failure(
            StatusCode::FORBIDDEN,
            "Swarm delegation is disabled in Harness settings",
        ));
    }
    Ok(next.run(request).await)
}
pub(crate) fn routes(app: App) -> Router<App> {
    Router::new()
        .route("/swarm/profiles", get(profiles))
        .route("/swarm/spawn", post(spawn))
        .route("/swarm/status", get(status))
        .route("/swarm/wait", post(wait))
        .route("/swarm/stop", post(stop))
        .route_layer(axum::middleware::from_fn_with_state(app, require_enabled))
}
pub(crate) struct Worker {
    pub id: String,
    pub snapshot: Value,
}
const DEPTH: &str = "Subagents cannot spawn nested subagents (max depth 1)";
const LIMIT: &str = "Too many concurrent subagents (max 4 per run)";
pub(crate) fn admit(runs: &HashMap<String, runs::Active>, parent: &str) -> anyhow::Result<()> {
    let p = runs
        .get(parent)
        .ok_or_else(|| anyhow::anyhow!("Inactive parent"))?;
    anyhow::ensure!(p.log.parent_run_id.is_none(), DEPTH);
    anyhow::ensure!(
        runs.values()
            .filter(|a| a.log.parent_run_id.as_deref() == Some(parent))
            .count()
            < 4,
        LIMIT
    );
    Ok(())
}
fn failure(code: StatusCode, msg: &str) -> Failure {
    (code, Json(json!({"error":msg})))
}
fn bad(e: anyhow::Error) -> Failure {
    let msg = e.to_string();
    failure(
        match msg.as_str() {
            DEPTH => StatusCode::FORBIDDEN,
            LIMIT => StatusCode::TOO_MANY_REQUESTS,
            "Inactive parent" => StatusCode::NOT_FOUND,
            _ => StatusCode::BAD_REQUEST,
        },
        &msg,
    )
}
fn compact(mut v: Value) -> Value {
    v.as_object_mut().unwrap().retain(|_, x| !x.is_null());
    v
}
pub(crate) async fn profiles(State(app): State<App>) -> Reply {
    let cfg = app.settings.config().map_err(bad)?;
    let profiles: Vec<_> = cfg
        .agent_profiles
        .iter()
        .map(|p| {
            compact(json!({
                "id": p.id, "name": p.name, "role": p.role, "notes": p.notes, "provider": p.provider,
                "model": p.model, "reasoningEffort": p.reasoning_effort, "accessMode": p.access_mode
            }))
        })
        .collect();
    Ok(Json(json!({"profiles":profiles})))
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Spawn {
    role: Option<String>,
    access_mode: Option<AgentAccessMode>,
    run_id: String,
    prompt: String,
    profile_id: Option<String>,
    profile: Option<String>,
    title: Option<String>,
    artifact_ids: Vec<String>,
    note_ids: Vec<String>,
}
pub(crate) async fn spawn(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<bridge::Target>,
    Json(mut body): Json<Spawn>,
) -> Reply {
    bound.bind_run(&mut body.run_id);
    allow_write(&app, &body.run_id)?;
    let prompt = body.prompt.trim();
    if prompt.is_empty() {
        return Err(failure(StatusCode::BAD_REQUEST, "Missing prompt"));
    }
    let parent = body.run_id;
    let (dir, mut opts) = {
        let runs = app.runs.lock().unwrap();
        admit(&runs, &parent).map_err(bad)?;
        let p = &runs[&parent].log;
        (
            p.space_dir.clone(),
            AgentRunOptions {
                blind_mode: p.blind_mode,
                parent_run_id: Some(parent.clone()),
                root_run_id: Some(p.root_run_id.clone().unwrap_or_else(|| parent.clone())),
                provider: Some(p.provider),
                acp_provider_id: p.acp_provider_id.clone(),
                model: p.model.clone(),
                reasoning_effort: p.reasoning_effort.clone(),
                access_mode: p.access_mode,
                ..Default::default()
            },
        )
    };
    let cfg = app.settings.config().map_err(bad)?;
    let mut title = body
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(key) = [body.profile_id, body.profile]
        .iter()
        .flatten()
        .map(|s| s.trim())
        .find(|s| !s.is_empty())
    {
        let p = cfg
            .agent_profiles
            .iter()
            .find(|p| p.id == key)
            .or_else(|| {
                cfg.agent_profiles
                    .iter()
                    .find(|p| p.name.to_lowercase() == key.to_lowercase())
            })
            .ok_or_else(|| failure(StatusCode::NOT_FOUND, "Unknown profile"))?;
        opts.profile_id = Some(p.id.clone());
        opts.provider = Some(p.provider);
        opts.acp_provider_id = p.acp_provider_id.clone();
        opts.model = Some(p.model.clone());
        opts.fast_mode = p.fast_mode;
        opts.role = p.role.clone();
        opts.reasoning_effort = Some(p.reasoning_effort.clone());
        opts.access_mode = Some(p.access_mode);
        title = title.or(Some(&p.name));
    }
    opts.role = body.role.or(opts.role);
    opts.access_mode = body.access_mode.or(opts.access_mode);
    opts.title = Some(
        title
            .map(str::to_owned)
            .unwrap_or_else(|| prompt.chars().take(36).collect()),
    );
    let board = app.store.board(&dir).map_err(bad)?;
    if body
        .artifact_ids
        .iter()
        .any(|id| !board.artifacts.iter().any(|a| a.id == *id))
        || body
            .note_ids
            .iter()
            .any(|id| !board.notes.iter().any(|n| n.id == *id))
    {
        return Err(failure(StatusCode::NOT_FOUND, "Unknown artifact or note"));
    }
    let selection = SelectionSnapshot {
        section_ids: vec![],
        artifact_ids: body.artifact_ids,
        note_ids: body.note_ids,
    };
    let id = app
        .run(dir.clone(), prompt.into(), None, selection, opts.clone())
        .map_err(bad)?;
    Ok(Json(compact(json!({
        "runId": id, "parentRunId": parent, "logPath": runs::path(&dir, &id), "title": opts.title, "role": opts.role,
        "profileId": opts.profile_id, "provider": opts.provider, "model": opts.model, "status": "running"
    }))))
}
fn metadata(l: &RunLogEntry, token: &str) -> Value {
    let redact = |s: &str| s.replace(token, "[redacted]");
    let end = l
        .finished_at
        .as_deref()
        .and_then(|v| chrono::DateTime::parse_from_rfc3339(v).ok())
        .unwrap_or_else(|| chrono::Utc::now().fixed_offset());
    let elapsed = chrono::DateTime::parse_from_rfc3339(&l.started_at)
        .map(|start| (end - start).num_milliseconds().max(0))
        .unwrap_or_default();
    compact(json!({
        "id": l.run_id, "runId": l.run_id, "parentRunId": l.parent_run_id,
        "title": l.title.as_deref().map(redact), "profileId": l.profile_id,
        "provider": l.provider, "model": l.model, "status": l.status,
        "error": l.error.as_deref().map(redact), "elapsedMs": elapsed,
        "logPath": runs::path(&l.space_dir, &l.run_id)
    }))
}
pub(crate) fn summary(l: &RunLogEntry, token: &str, final_message: Option<&str>) -> Value {
    let mut result = metadata(l, token);
    let text = final_message
        .unwrap_or(&l.response_text)
        .replace(token, "[redacted]");
    let output = match text.char_indices().rev().nth(3999) {
        Some((i, _)) if i > 0 => format!(
            "[truncated earlier output; full run log: {}]\n{}",
            result["logPath"].as_str().unwrap(),
            &text[i..]
        ),
        _ => text,
    };
    let details = compact(json!({
        "role": l.role.as_deref().map(|s| s.replace(token, "[redacted]")),
        "responseText": output, "committedArtifactIds": l.committed_artifact_ids,
        "commandCount": l.commands.len(), "startedAt": l.started_at, "finishedAt": l.finished_at
    }));
    result
        .as_object_mut()
        .unwrap()
        .extend(details.as_object().unwrap().clone());
    result
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Targets {
    run_id: String,
    ids: String,
    worker_ids: Vec<String>,
    timeout_secs: Option<i64>,
}
fn targets(app: &App, parent: &str, ids: &[String], strict: bool) -> Result<Vec<String>, Failure> {
    if parent.trim().is_empty() {
        return Err(failure(StatusCode::BAD_REQUEST, "Missing runId"));
    }
    let active = app.runs.lock().unwrap().contains_key(parent);
    let map = app.workers.lock().unwrap();
    if !active && !map.contains_key(parent) {
        return Err(failure(StatusCode::FORBIDDEN, "Inactive parent"));
    }
    let workers = map.get(parent).map(Vec::as_slice).unwrap_or_default();
    if strict && ids.iter().any(|id| !workers.iter().any(|w| w.id == *id)) {
        return Err(failure(StatusCode::NOT_FOUND, "Unknown worker"));
    }
    Ok(workers
        .iter()
        .filter(|w| ids.is_empty() || ids.contains(&w.id))
        .map(|w| w.id.clone())
        .collect())
}
fn snapshot(app: &App, parent: &str, ids: &[String], output: bool) -> (bool, Vec<Value>) {
    let runs = app.runs.lock().unwrap();
    let map = app.workers.lock().unwrap();
    let mut done = true;
    let workers = map
        .get(parent)
        .into_iter()
        .flatten()
        .filter(|w| ids.contains(&w.id))
        .map(|w| {
            if w.snapshot["status"] == "running" {
                done = false;
                if let Some(active) = runs.get(&w.id) {
                    return if output {
                        summary(&active.log, &app.token, None)
                    } else {
                        metadata(&active.log, &app.token)
                    };
                }
            }
            if output {
                w.snapshot.clone()
            } else {
                [
                    "id",
                    "runId",
                    "parentRunId",
                    "title",
                    "profileId",
                    "provider",
                    "model",
                    "status",
                    "elapsedMs",
                    "error",
                    "logPath",
                ]
                .into_iter()
                .filter_map(|k| w.snapshot.get(k).map(|v| (k.to_owned(), v.clone())))
                .collect::<serde_json::Map<_, _>>()
                .into()
            }
        })
        .collect();
    (done || !runs.contains_key(parent), workers)
}
pub(crate) async fn status(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<bridge::Target>,
    Query(mut q): Query<Targets>,
) -> Reply {
    bound.bind_run(&mut q.run_id);
    let ids = q
        .ids
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let ids = targets(&app, &q.run_id, &ids, false)?;
    Ok(Json(
        json!({"workers":snapshot(&app,&q.run_id,&ids,false).1}),
    ))
}
pub(crate) async fn wait(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<bridge::Target>,
    Json(mut q): Json<Targets>,
) -> Reply {
    bound.bind_run(&mut q.run_id);
    let ids = targets(&app, &q.run_id, &q.worker_ids, true)?;
    let deadline =
        Instant::now() + Duration::from_secs(q.timeout_secs.unwrap_or(300).clamp(1, 600) as u64);
    loop {
        let notified = app.swarm_notify.notified();
        let (done, workers) = snapshot(&app, &q.run_id, &ids, true);
        if done || Instant::now() >= deadline {
            return Ok(Json(json!({"timedOut":!done,"workers":workers})));
        }
        let _ = timeout_at(deadline, notified).await;
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stop {
    #[serde(default)]
    run_id: String,
    worker_id: String,
}
async fn stop(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<bridge::Target>,
    Json(mut q): Json<Stop>,
) -> Reply {
    bound.bind_run(&mut q.run_id);
    allow_write(&app, &q.run_id)?;
    targets(&app, &q.run_id, std::slice::from_ref(&q.worker_id), true)?;
    app.cancel(&q.worker_id);
    Ok(Json(json!({"ok":true,"workerId":q.worker_id})))
}

#[test]
fn child_mode_never_exceeds_either_ceiling() {
    use AgentAccessMode::*;
    use AgentProvider::*;
    let modes = [Plan, Default, AcceptEdits, Auto, FullAccess];
    for provider in [Codex, Claude, Antigravity, Acp] {
        for mode in modes {
            let parent = RunLogEntry {
                provider,
                access_mode: Some(mode),
                ..RunLogEntry::default()
            };
            for worker in [Codex, Claude, Antigravity, Acp] {
                for requested in modes {
                    let effective = clamp(&parent, worker, requested);
                    assert!(capability(worker, effective) <= capability(provider, mode));
                    assert!(capability(worker, effective) <= capability(worker, requested));
                    if provider == worker && requested == mode {
                        assert_eq!(effective, mode);
                    }
                }
            }
        }
    }
    let parent = RunLogEntry {
        provider: Codex,
        access_mode: Some(Auto),
        ..RunLogEntry::default()
    };
    assert_eq!(clamp(&parent, Antigravity, FullAccess), AcceptEdits);
    assert_eq!(clamp(&parent, Acp, Auto), AcceptEdits);
    assert_eq!(clamp(&parent, Codex, FullAccess), Auto);
}

#[test]
fn worker_output_prefers_final_message_or_unicode_tail() {
    let log = RunLogEntry {
        run_id: "worker".into(),
        space_dir: "space".into(),
        response_text: format!("{}verified", "한".repeat(4100)),
        ..Default::default()
    };
    let result = summary(&log, "secret", Some("final secret"));
    assert_eq!(result["responseText"], "final [redacted]");
    let result = summary(&log, "secret", None);
    let (marker, tail) = result["responseText"]
        .as_str()
        .unwrap()
        .split_once('\n')
        .unwrap();
    assert!(marker.contains(result["logPath"].as_str().unwrap()));
    assert_eq!(tail.chars().count(), 4000);
    assert!(tail.ends_with("verified"));
}
