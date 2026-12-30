use crate::{bridge::Backend, *};
use anyhow::{ensure, Result};
use chrono::Utc;
use std::{collections::HashSet, fs, path::Path};
use tokio::sync::oneshot;

pub(crate) struct SteerPayload {
    pub prompt: String,
    pub extra_images: Vec<String>,
}
pub(crate) struct Active {
    pub steer_tx: Option<tokio::sync::mpsc::UnboundedSender<SteerPayload>>,
    pub log: RunLogEntry,
    pub final_message: Option<String>,
    pub cancel: oneshot::Sender<()>,
    pub(crate) pending_images: Vec<String>,
    pub(crate) resume_thread: Option<String>,
    pending: HashSet<String>,
    thinking: bool,
    last_was_message_delta: bool,
}
pub(crate) fn path(space: &str, id: &str) -> std::path::PathBuf {
    Path::new(space).join("runs").join(format!("{id}.json"))
}
pub(crate) fn save(log: &RunLogEntry, token: &str) -> Result<()> {
    let dir = Path::new(&log.space_dir).join("runs");
    fs::create_dir_all(&dir)?;
    let data = serde_json::to_string_pretty(log)?.replace(token, "[redacted]");
    store::atomic(&path(&log.space_dir, &log.run_id), data.as_bytes())
}
pub fn get(space_dir: &str, run_id: &str) -> Result<RunLogEntry> {
    ensure!(
        !run_id.is_empty()
            && run_id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
        "Invalid run ID"
    );
    let path = path(space_dir, run_id);
    ensure!(path.symlink_metadata()?.is_file(), "Invalid log file");
    let log: RunLogEntry = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(log.run_id == run_id, "Mismatched run ID");
    Ok(log)
}
pub fn list(space_dir: &str) -> Result<Vec<RunLogEntry>> {
    let dir = Path::new(space_dir).join("runs");
    if !dir.try_exists()? {
        return Ok(vec![]);
    }
    let mut logs = vec![];
    for entry in fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        if let Some(id) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".json"))
        {
            if let Ok(log) = get(space_dir, id) {
                logs.push(log)
            }
        }
    }
    logs.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    logs.truncate(200);
    Ok(logs)
}
pub fn read_sessions(space_dir: &str) -> Result<Option<serde_json::Value>> {
    let dir = Path::new(space_dir);
    ensure!(dir.is_dir(), "Space directory does not exist");
    let path = dir.join("sessions.json");
    if !path.try_exists()? {
        return Ok(None);
    }
    ensure!(path.symlink_metadata()?.is_file(), "Invalid sessions file");
    let v: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
    Ok(Some(v))
}
pub fn write_sessions(space_dir: &str, data: &serde_json::Value, token: &str) -> Result<()> {
    let dir = Path::new(space_dir);
    ensure!(dir.is_dir(), "Space directory does not exist");
    let raw = serde_json::to_string_pretty(data)?.replace(token, "[redacted]");
    ensure!(raw.len() <= 20 * 1024 * 1024, "Sessions payload too large");
    store::atomic(&dir.join("sessions.json"), raw.as_bytes())
}
#[test]
fn context_usage_roundtrips_and_accepts_legacy_logs() {
    let mut value = serde_json::to_value(RunLogUsage::default()).unwrap();
    assert!(value.get("contextTokens").is_none() && value.get("contextWindow").is_none());
    let legacy: RunLogUsage = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(legacy, RunLogUsage::default());
    value["contextTokens"] = 123.into();
    value["contextWindow"] = 272_000.into();
    let usage: RunLogUsage = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(usage.context_tokens, Some(123));
    assert_eq!(usage.context_window, Some(272_000));
    assert_eq!(serde_json::to_value(usage).unwrap(), value);
}

/// Turn totals add up every model call, and each command causes another call.
/// Without a per-call count, use the mean call once the sum cannot fit the window.
fn estimate_context_tokens(raw: u64, commands: usize, window: u64) -> u64 {
    if raw <= window {
        return raw;
    }
    (raw / (commands as u64 + 1)).min(window)
}
#[test]
fn context_estimate_stays_within_window() {
    assert_eq!(estimate_context_tokens(121, 0, 272_000), 121);
    assert_eq!(estimate_context_tokens(100_527, 1, 400_000), 100_527);
    assert_eq!(estimate_context_tokens(862_974, 16, 400_000), 50_763);
    assert_eq!(estimate_context_tokens(900_000, 1, 400_000), 400_000);
    assert_eq!(estimate_context_tokens(900_000, 0, 400_000), 400_000);
}

impl Backend {
    pub fn steer_agent(
        &self,
        run_id: &str,
        prompt: String,
        extra_images: Vec<String>,
    ) -> Result<SteerResult> {
        let text = prompt.trim().to_owned();
        ensure!(!text.is_empty(), "Empty steering prompt");
        let failed = |reason: &str| {
            Ok(SteerResult {
                delivered: false,
                reason: Some(reason.into()),
            })
        };
        let space = {
            let runs = self.runs.lock().unwrap();
            let Some(active) = runs.get(run_id) else {
                return failed("not_running");
            };
            if active.steer_tx.is_none() {
                return failed("unsupported");
            }
            if active.log.blind_mode && !extra_images.is_empty() {
                return failed("blind_mode");
            }
            active.log.space_dir.clone()
        };
        let extra_images = codex::validated_images(&space, &extra_images)?;
        let runs = self.runs.lock().unwrap();
        let Some(active) = runs.get(run_id) else {
            return failed("not_running");
        };
        let Some(tx) = &active.steer_tx else {
            return failed("closed");
        };
        if tx
            .send(SteerPayload {
                prompt: text.clone(),
                extra_images,
            })
            .is_err()
        {
            return failed("closed");
        }
        (self.emit)(AgentEvent::UserSteered {
            run_id: run_id.into(),
            text,
        });
        Ok(SteerResult {
            delivered: true,
            reason: None,
        })
    }

    pub(crate) fn usage_delta(&self, thread: &str, resumed: bool, counts: &mut RunLogUsage) {
        let mut map = self.watermarks.lock().unwrap();
        let previous = map.insert(thread.into(), counts.clone());
        if let Err(e) = fs::create_dir_all(self.settings.dir())
            .map_err(anyhow::Error::from)
            .and_then(|_| {
                store::atomic(
                    &self.settings.dir().join("codex_totals.json"),
                    &serde_json::to_vec(&*map)?,
                )
            })
        {
            eprintln!("Failed to save Codex usage: {e}")
        }
        if let Some(p) = previous.filter(|p| {
            resumed
                && counts.total_tokens >= p.total_tokens
                && counts.input_tokens >= p.input_tokens
                && counts.output_tokens >= p.output_tokens
        }) {
            counts.total_tokens = counts.total_tokens.saturating_sub(p.total_tokens);
            counts.input_tokens = counts.input_tokens.saturating_sub(p.input_tokens);
            counts.output_tokens = counts.output_tokens.saturating_sub(p.output_tokens);
            counts.cached_input_tokens = counts
                .cached_input_tokens
                .saturating_sub(p.cached_input_tokens);
            counts.reasoning_output_tokens = counts
                .reasoning_output_tokens
                .map(|v| v.saturating_sub(p.reasoning_output_tokens.unwrap_or_default()));
        }
    }

    pub(crate) fn pending_run(&self, dir: &str, pid: &str) -> Option<String> {
        self.runs
            .lock()
            .unwrap()
            .values()
            .find(|a| a.log.space_dir == dir && a.pending.contains(pid))
            .map(|a| a.log.run_id.clone())
    }
    pub(crate) fn creator_active(&self, id: &str) -> bool {
        self.runs
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|run| run.log.creator_mode)
    }

    pub(crate) fn begin_run(&self, log: RunLogEntry, cancel: oneshot::Sender<()>) -> Result<()> {
        // Admission and insertion share the lock with parent removal.
        let mut runs = self.runs.lock().unwrap();
        if let Some(tid) = &log.thread_id {
            anyhow::ensure!(
                !self.compacting.lock().unwrap().contains(tid),
                "Thread is compacting"
            );
        }
        if let Some(parent) = &log.parent_run_id {
            swarm::admit(&runs, parent)?;
        }
        save(&log, &self.token)?;
        if let Some(parent) = &log.parent_run_id {
            self.workers
                .lock()
                .unwrap()
                .entry(parent.clone())
                .or_default()
                .push(swarm::Worker {
                    id: log.run_id.clone(),
                    snapshot: swarm::summary(&log, &self.token, None),
                });
        }
        runs.insert(
            log.run_id.clone(),
            Active {
                steer_tx: None,
                final_message: None,
                resume_thread: log.thread_id.clone(),
                pending_images: Vec::new(),
                log,
                cancel,
                pending: Default::default(),
                thinking: false,
                last_was_message_delta: false,
            },
        );
        Ok(())
    }
    pub(crate) fn emit_pending(
        &self,
        run: &str,
        pid: &str,
        dir: &str,
        parent_ids: Vec<String>,
        label: String,
        method: Option<String>,
        stage: Option<ArtifactStage>,
    ) -> bool {
        let mut runs = self.runs.lock().unwrap();
        let Some(active) = runs.get_mut(run) else {
            return false;
        };
        if active.pending.insert(pid.into()) {
            active.thinking = false;
            active.last_was_message_delta = false;
            (self.emit)(AgentEvent::ArtifactPending {
                run_id: run.into(),
                pending_id: pid.into(),
                space_dir: dir.into(),
                parent_ids,
                label,
                method,
                stage,
            });
        }
        true
    }
    pub(crate) fn emit_pending_progress(
        &self,
        run: &str,
        pid: &str,
        dir: &str,
        percent: Option<f64>,
        stage: Option<String>,
        message: Option<String>,
        preview_path: Option<String>,
    ) -> bool {
        let mut runs = self.runs.lock().unwrap();
        let Some(active) = runs
            .get_mut(run)
            .filter(|a| a.log.space_dir == dir && a.pending.contains(pid))
        else {
            return false;
        };
        active.thinking = false;
        active.last_was_message_delta = false;
        (self.emit)(AgentEvent::ArtifactPendingProgress {
            run_id: run.into(),
            pending_id: pid.into(),
            space_dir: dir.into(),
            percent,
            stage,
            message,
            preview_path,
        });
        true
    }
    pub(crate) fn finish_pending(&self, run: &str, pid: &str, artifact_id: Option<String>) {
        let mut runs = self.runs.lock().unwrap();
        if let Some(active) = runs.get_mut(run) {
            if active.pending.remove(pid) {
                active.thinking = false;
                active.last_was_message_delta = false;
                (self.emit)(AgentEvent::ArtifactPendingDone {
                    run_id: run.into(),
                    pending_id: pid.into(),
                    artifact_id,
                });
            }
        }
    }
    fn cleanup_pending(&self, active: &mut Active) {
        for pending_id in active.pending.drain() {
            (self.emit)(AgentEvent::ArtifactPendingDone {
                run_id: active.log.run_id.clone(),
                pending_id,
                artifact_id: None,
            });
        }
    }
    pub fn cancel(&self, id: &str) {
        self.plugins.request_run_cancel(id);
        self.end_run(
            id,
            AgentEvent::Error {
                error_kind: Some(AgentErrorKind::Cancelled),
                run_id: id.into(),
                message: "취소되었습니다".into(),
            },
            true,
        );
        let children: Vec<_> = self
            .runs
            .lock()
            .unwrap()
            .values()
            .filter(|a| a.log.parent_run_id.as_deref() == Some(id))
            .map(|a| a.log.run_id.clone())
            .collect();
        for child in children {
            self.cancel(&child);
        }
        self.swarm_notify.notify_waiters();
    }
    pub async fn cancel_all_and_wait(&self, timeout: std::time::Duration) {
        self.cancel_all();
        let _ = tokio::time::timeout(timeout, self.runners.closed()).await;
    }
    pub(crate) fn mark_compacted(&self, thread_id: &str) {
        self.announced
            .lock()
            .unwrap()
            .entry(thread_id.to_owned())
            .or_default()
            .compact();
        self.last_context_tokens.lock().unwrap().remove(thread_id);
        self.attached.lock().unwrap().remove(thread_id);
    }
    pub fn cancel_all(&self) {
        let ids: Vec<_> = self.runs.lock().unwrap().keys().cloned().collect();
        for id in ids {
            self.cancel(&id)
        }
    }
    fn end_run(&self, id: &str, mut event: AgentEvent, cancelled: bool) {
        let Some(mut active) = self.runs.lock().unwrap().remove(id) else {
            return;
        };
        active.steer_tx = None;
        self.cleanup_pending(&mut active);
        if cancelled {
            let _ = active.cancel.send(());
        }
        let log = &mut active.log;
        log.finished_at = Some(Utc::now().to_rfc3339());
        match &mut event {
            AgentEvent::Finished {
                thread_id, usage, ..
            } => {
                if matches!(log.provider, AgentProvider::Codex) {
                    if let (Some(thread), Some(counts)) = (
                        thread_id.as_ref().or(log.thread_id.as_ref()),
                        usage.as_mut(),
                    ) {
                        self.usage_delta(
                            thread,
                            active.resume_thread.as_deref() == Some(thread),
                            counts,
                        );
                    }
                    if let Some(counts) = usage.as_mut() {
                        // Estimate the post-turn footprint after subtracting cumulative totals.
                        // Cached input is already included in input_tokens.
                        let window = *counts.context_window.get_or_insert_with(|| {
                            codex::estimate_context_window("codex", log.model.as_deref())
                        });
                        counts.context_tokens.get_or_insert(estimate_context_tokens(
                            counts.input_tokens.saturating_add(counts.output_tokens),
                            log.commands.len(),
                            window,
                        ));
                    }
                }
                if log.provider == AgentProvider::Claude {
                    if let Some(counts) = usage.as_mut() {
                        counts.context_window.get_or_insert_with(|| {
                            codex::estimate_context_window("claude", log.model.as_deref())
                        });
                    }
                }
                log.usage = usage.clone();
                // Only the terminal event that wins removal from runs can publish keys.
                if let Some(id) = thread_id.as_ref() {
                    let mut attached = self.attached.lock().unwrap();
                    if active
                        .resume_thread
                        .as_ref()
                        .is_some_and(|previous| previous != id)
                    {
                        attached.remove(id);
                    } else if !active.pending_images.is_empty() {
                        attached
                            .entry(id.clone())
                            .or_default()
                            .extend(active.pending_images);
                    }
                }
                if let (Some(id), Some(now)) = (
                    thread_id.as_ref().or(log.thread_id.as_ref()),
                    usage.as_ref().and_then(|u| u.context_tokens),
                ) {
                    let previous = self
                        .last_context_tokens
                        .lock()
                        .unwrap()
                        .insert(id.clone(), now);
                    if previous.is_some_and(|prev| prev >= 40_000 && now.saturating_mul(2) < prev) {
                        self.mark_compacted(id);
                    }
                }
                log.status = "done".into();
                if thread_id.is_some() {
                    log.thread_id = thread_id.clone()
                }
            }
            AgentEvent::Error {
                message,
                error_kind,
                ..
            } => {
                error_kind.get_or_insert_with(|| classify_error(message, cancelled));
                log.status = if cancelled { "cancelled" } else { "error" }.into();
                log.error = Some(message.clone())
            }
            _ => unreachable!(),
        }
        if let Err(e) = save(log, &self.token) {
            eprintln!("Failed to save run log: {e}")
        }
        if let Some(parent) = &log.parent_run_id {
            if let Some(worker) = self
                .workers
                .lock()
                .unwrap()
                .get_mut(parent)
                .and_then(|ws| ws.iter_mut().find(|w| w.id == id))
            {
                worker.snapshot = swarm::summary(log, &self.token, active.final_message.as_deref());
            }
        }
        if !cancelled {
            self.swarm_notify.notify_waiters();
        }
        (self.emit)(event)
    }
    pub(crate) fn emit_event(&self, mut event: AgentEvent) {
        use AgentEvent::*;
        let id = match &event {
            UserSteered { run_id, .. }
            | QuestionsAsked { run_id, .. }
            | PlanUpdated { run_id, .. }
            | Started { run_id, .. }
            | Thread { run_id, .. }
            | Thinking { run_id, .. }
            | CommandStart { run_id, .. }
            | CommandEnd { run_id, .. }
            | MessageDelta { run_id, .. }
            | MessageDone { run_id, .. }
            | ArtifactCommitted { run_id, .. }
            | ArtifactPending { run_id, .. }
            | ArtifactPendingProgress { run_id, .. }
            | ArtifactPendingDone { run_id, .. } => run_id,
            Finished { run_id, .. } | Error { run_id, .. } => {
                return self.end_run(&run_id.clone(), event, false)
            }
        };
        let mut runs = self.runs.lock().unwrap();
        let Some(active) = runs.get_mut(id) else {
            return;
        };
        let log = &mut active.log;
        match &mut event {
            Thread {
                thread_id,
                account_id,
                ..
            } => {
                *account_id = log.account_id.clone();
                log.thread_id = Some(thread_id.clone());
            }
            PlanUpdated { steps, .. } => {
                for step in steps.iter_mut() {
                    step.title = step.title.replace(&self.token, "[redacted]");
                }
                log.plan = Some(steps.clone());
            }
            Thinking { text, delta, .. } => {
                if !active.thinking {
                    log.thinking.push(String::new())
                }
                let last = log.thinking.last_mut().unwrap();
                if *delta != Some(true) && !last.is_empty() {
                    last.push('\n');
                }
                last.push_str(text);
            }
            CommandStart { id, command, .. } | CommandEnd { id, command, .. } => {
                let cmd = match log.commands.iter_mut().find(|c| c.id == *id) {
                    Some(c) => c,
                    None => {
                        log.commands.push(RunLogCommand {
                            id: id.clone(),
                            command: command.clone(),
                            ..Default::default()
                        });
                        log.commands.last_mut().unwrap()
                    }
                };
                if let CommandEnd {
                    exit_code, output, ..
                } = &event
                {
                    cmd.exit_code = *exit_code;
                    cmd.output = output.as_ref().map(|s| {
                        s.replace(&self.token, "[redacted]")
                            .chars()
                            .take(4096)
                            .collect()
                    })
                }
            }
            MessageDelta { text, .. } => {
                if !active.last_was_message_delta
                    && !log.response_text.is_empty()
                    && !log.response_text.ends_with('\n')
                {
                    log.response_text.push_str("\n\n");
                }
                log.response_text.push_str(text);
            }
            MessageDone { text, .. } => log.response_text = text.clone(),
            ArtifactCommitted { artifact, .. } => {
                log.committed_artifact_ids.push(artifact.id.clone())
            }
            _ => {}
        }
        active.last_was_message_delta = matches!(event, MessageDelta { .. });
        active.thinking = matches!(event, Thinking { .. });
        (self.emit)(event);
    }
}

#[derive(Debug)]
pub(crate) struct ProviderFailure(pub AgentErrorKind, pub String);
impl std::fmt::Display for ProviderFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}
impl std::error::Error for ProviderFailure {}
pub(crate) fn provider_error_kind(error: &anyhow::Error) -> AgentErrorKind {
    error
        .downcast_ref::<ProviderFailure>()
        .map(|e| e.0)
        .unwrap_or_else(|| classify_error(&error.to_string(), false))
}

// Fallback for upstream CLIs that only report unstructured diagnostics.
pub fn classify_error(message: &str, cancelled: bool) -> AgentErrorKind {
    use AgentErrorKind::*;
    if cancelled {
        return Cancelled;
    }
    let lower = message.to_lowercase();
    let has = |terms: &[&str]| terms.iter().any(|term| lower.contains(term));
    if has(&[
        "out of credits",
        "rate limit",
        "rate_limit",
        "usage limit",
        "quota",
        "429",
        "too many requests",
        "credit balance",
        "limit reached",
        "overloaded",
    ]) {
        Quota
    } else if has(&[
        "unauthorized",
        "not logged in",
        "authentication",
        "401",
        "login required",
        "invalid_api_key",
        "invalid api key",
    ]) {
        Auth
    } else if has(&[
        "session not found",
        "thread not found",
        "no conversation found",
        "cannot resume",
        "invalid session",
    ]) {
        ResumeMissing
    } else {
        Other
    }
}
