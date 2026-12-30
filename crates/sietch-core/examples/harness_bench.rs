use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use sietch_core::{
    bridge::Backend,
    runs,
    settings::{DelegationMode, Settings},
    store::{atomic, Store},
    AgentAccessMode, AgentEvent, AgentProvider, AgentRunOptions, RunLogUsage,
};
use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc::{self, UnboundedReceiver};

const HELP: &str = "Run a live multi-turn Sietch benchmark (may incur provider charges).

Usage: harness_bench
  --provider <codex|claude|antigravity>
  --model <model-id>
  --thinking <effort-id>
  --mode <plan|default|accept-edits|auto|full-access>
  --space <absolute-space-dir>
  --isolate <true|false> (legacy option, isolation is always enabled)
  --delegation <off|available|orchestrator>
  --prompts-file <path-to-utf8-json-string-array>

All flags are required. Creates or opens the Space and writes its run logs.
Stops on failure, timeout (180s per turn), or a missing resume thread.";

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Args {
    provider: AgentProvider,
    model: String,
    thinking: String,
    mode: AgentAccessMode,
    space: PathBuf,
    isolate: bool,
    delegation: DelegationMode,
    prompts_file: PathBuf,
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Args> {
    let mut fields = serde_json::Map::new();
    while let Some(flag) = args.next() {
        let key = flag.strip_prefix("--").context("Expected --flag")?;
        let value = args
            .next()
            .with_context(|| format!("Missing value for {flag}"))?;
        ensure!(
            !value.trim().is_empty() && !value.starts_with("--"),
            "Missing value for {flag}"
        );
        let value = if key == "isolate" {
            Value::Bool(value.parse().context("--isolate requires true or false")?)
        } else {
            Value::String(value)
        };
        ensure!(
            fields.insert(key.into(), value).is_none(),
            "Duplicate {flag}"
        );
    }
    let args: Args = serde_json::from_value(Value::Object(fields))?;
    ensure!(
        args.space.is_absolute() && args.space.parent().is_some(),
        "Expected an absolute Space directory below the filesystem root"
    );
    Ok(args)
}

fn isolated_settings(source: &Path, dir: &Path, args: &Args) -> Result<Settings> {
    for name in ["settings.json", "secrets.json"] {
        let path = source.join(name);
        if path.try_exists()? {
            fs::copy(path, dir.join(name)).with_context(|| format!("Copying {name}"))?;
        }
    }
    // Patch the raw copy to preserve unknown keys and provider configuration.
    let path = dir.join("settings.json");
    let mut config = if path.try_exists()? {
        serde_json::from_slice::<Value>(&fs::read(&path)?)?
    } else {
        json!({})
    };
    ensure!(config.is_object(), "Invalid settings object");
    config["spacesRoot"] = json!(args.space.parent());
    let harness = &mut config["harness"];
    ensure!(
        harness.is_null() || harness.is_object(),
        "Invalid harness settings"
    );
    harness["isolateCli"] = json!(args.isolate);
    harness["delegation"] = json!(args.delegation);
    harness["includeSwarm"] = json!(args.delegation != DelegationMode::Off);
    harness["autoAiTitle"] = json!(false);
    atomic(&path, &serde_json::to_vec(&config)?)?;
    Ok(Settings::new(dir.into()))
}

#[derive(Default)]
struct Events {
    commands: HashMap<String, Option<i64>>,
    answer: String,
    usage: Option<RunLogUsage>,
    error: Option<String>,
}

impl Events {
    fn record(&mut self, run: &str, event: AgentEvent) -> bool {
        use AgentEvent::*;
        match event {
            CommandStart { run_id, id, .. } if run_id == run => {
                self.commands.entry(id).or_default();
            }
            CommandEnd {
                run_id,
                id,
                exit_code,
                ..
            } if run_id == run => {
                self.commands.insert(id, exit_code);
            }
            MessageDelta { run_id, text } if run_id == run => self.answer.push_str(&text),
            MessageDone { run_id, text } if run_id == run => self.answer = text,
            Finished { run_id, usage, .. } if run_id == run => {
                self.usage = usage;
                return true;
            }
            Error {
                run_id, message, ..
            } if run_id == run => {
                self.error = Some(message);
                return true;
            }
            _ => {}
        }
        false
    }

    async fn wait(&mut self, run: &str, rx: &mut UnboundedReceiver<AgentEvent>) -> Result<()> {
        while !self.record(run, rx.recv().await.context("Backend event stream closed")?) {}
        Ok(())
    }
}

async fn benchmark(
    backend: &Arc<Backend>,
    args: &Args,
    space: String,
    prompts: Vec<String>,
    mut rx: UnboundedReceiver<AgentEvent>,
) -> Result<Value> {
    let preview = backend.preview_agent_harness(
        Some(space.clone()),
        Some(args.provider),
        None,
        None,
        None,
    )?;
    let options = AgentRunOptions {
        provider: Some(args.provider),
        model: Some(args.model.clone()),
        reasoning_effort: Some(args.thinking.clone()),
        access_mode: Some(args.mode),
        ..Default::default()
    };
    let mut thread = None;
    let mut turns = Vec::new();
    let mut totals = RunLogUsage::default();
    let (mut wall, mut commands, mut failed) = (0u128, 0usize, 0usize);
    for (index, prompt) in prompts.into_iter().enumerate() {
        let mut events = Events::default();
        let start = Instant::now();
        let id = backend.run(
            space.clone(),
            prompt,
            thread.clone(),
            Default::default(),
            options.clone(),
        )?;
        let remaining = Duration::from_secs(180).saturating_sub(start.elapsed());
        let timeout = match tokio::time::timeout(remaining, events.wait(&id, &mut rx)).await {
            Ok(result) => {
                result?;
                false
            }
            Err(_) => {
                backend.cancel(&id);
                true
            }
        };
        let elapsed = start.elapsed().as_millis();
        let log = runs::get(&space, &id)?;
        ensure!(log.finished_at.is_some(), "Missing terminal log for {id}");
        thread = log.thread_id.filter(|t| !t.is_empty());
        let usage = log.usage.or(events.usage).unwrap_or_default();
        let count = events.commands.len();
        let failures = events
            .commands
            .values()
            .filter(|code| code.is_some_and(|n| n != 0))
            .count();
        let error = if timeout {
            Some("Turn timed out after 180 seconds".to_owned())
        } else {
            log.error.or(events.error)
        };
        wall += elapsed;
        commands += count;
        failed += failures;
        totals.input_tokens += usage.input_tokens;
        totals.cached_input_tokens += usage.cached_input_tokens;
        totals.output_tokens += usage.output_tokens;
        turns.push(json!({
            "turn": index + 1, "runId": id, "status": log.status, "wallMs": elapsed,
            "inputTokens": usage.input_tokens, "cachedInputTokens": usage.cached_input_tokens,
            "outputTokens": usage.output_tokens, "contextTokens": usage.context_tokens.unwrap_or(0),
            "contextWindow": usage.context_window.unwrap_or(0), "commands": count,
            "failedCommands": failures, "answer": log.response_text, "error": error
        }));
        if timeout || log.status != "done" || thread.is_none() {
            break;
        }
    }
    let denom = if args.provider == AgentProvider::Antigravity {
        totals
            .input_tokens
            .saturating_add(totals.cached_input_tokens)
    } else {
        totals.input_tokens
    };
    let hit = if denom == 0 {
        0.0
    } else {
        100.0 * totals.cached_input_tokens as f64 / denom as f64
    };
    Ok(json!({
        "provider": args.provider, "model": args.model, "thinking": args.thinking,
        "mode": args.mode, "isolate": preview.isolation.iter().any(|item| item.provider == args.provider && item.isolated), "delegation": args.delegation,
        "threadId": thread, "turns": turns,
        "harnessPreview": {
            "freshEstTokens": preview.fresh_est_tokens, "freshChars": preview.fresh_chars,
            "resumedEstTokens": preview.resumed_est_tokens, "resumedChars": preview.resumed_chars
        },
        "totals": {
            "wallMs": wall, "inputTokens": totals.input_tokens, "cachedInputTokens": totals.cached_input_tokens,
            "outputTokens": totals.output_tokens, "cacheHitPct": hit, "commands": commands, "failedCommands": failed
        }
    }))
}

#[tokio::main]
async fn main() -> Result<()> {
    if env::args().skip(1).any(|a| a == "--help" || a == "-h") {
        println!("{HELP}");
        return Ok(());
    }
    let args = parse(env::args().skip(1))?;
    let file = fs::read_to_string(&args.prompts_file).context("Reading --prompts-file")?;
    let prompts: Vec<String> = serde_json::from_str(file.trim_start_matches('\u{feff}'))?;
    ensure!(
        !prompts.is_empty() && prompts.iter().all(|s| !s.trim().is_empty()),
        "Expected a nonempty array of nonblank prompts"
    );
    let temp = tempfile::tempdir()?;
    let settings = isolated_settings(Settings::home()?.dir(), temp.path(), &args)?;
    let store = Store::new(Arc::new(|_| {}));
    let title =
        (!args.space.join("board.json").try_exists()?).then(|| "Harness benchmark".to_owned());
    let space = store.open(&args.space, title)?.space_dir;
    let (tx, rx) = mpsc::unbounded_channel();
    let backend = Backend::start(
        store,
        settings,
        Arc::new(move |event| {
            let _ = tx.send(event);
        }),
    )
    .await?;
    let result = tokio::select! {
        result = benchmark(&backend, &args, space, prompts, rx) => result,
        _ = tokio::signal::ctrl_c() => Err(anyhow::anyhow!("Interrupted")),
    };
    backend.shutdown().await;
    println!("{}", result?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_patched_only_in_the_copy() -> Result<()> {
        let source = tempfile::tempdir()?;
        let copy = tempfile::tempdir()?;
        let original = br#"{"harness":{"autoAiTitle":true,"includeSkills":false},"unknown":42}"#;
        fs::write(source.path().join("settings.json"), original)?;
        fs::write(source.path().join("secrets.json"), b"{}")?;
        let space = source.path().join("space");
        let args = parse(
            [
                "--provider",
                "claude",
                "--model",
                "test",
                "--thinking",
                "low",
                "--mode",
                "accept-edits",
                "--space",
                space.to_str().unwrap(),
                "--isolate",
                "false",
                "--delegation",
                "available",
                "--prompts-file",
                "input.json",
            ]
            .into_iter()
            .map(String::from),
        )?;
        let settings = isolated_settings(source.path(), copy.path(), &args)?;
        let cfg = settings.config()?;
        assert!(
            cfg.harness.isolate_cli && !cfg.harness.auto_ai_title && cfg.harness.include_skills
        );
        assert!(cfg.harness.include_swarm);
        assert_eq!(cfg.harness.delegation, DelegationMode::Available);
        assert_eq!(Path::new(&cfg.spaces_root), source.path());
        let saved: Value = serde_json::from_slice(&fs::read(copy.path().join("settings.json"))?)?;
        assert_eq!(saved["unknown"], 42);
        assert_eq!(fs::read(source.path().join("settings.json"))?, original);
        assert_eq!(fs::read(copy.path().join("secrets.json"))?, b"{}");
        Ok(())
    }

    #[test]
    fn events_ignore_workers_and_count_each_command_once() {
        use AgentEvent::*;
        let mut events = Events::default();
        assert!(!events.record(
            "root",
            Error {
                run_id: "worker".into(),
                error_kind: None,
                message: "worker failed".into(),
            }
        ));
        assert!(!events.record(
            "root",
            CommandStart {
                run_id: "root".into(),
                id: "1".into(),
                command: "test".into(),
            }
        ));
        assert!(!events.record(
            "root",
            CommandEnd {
                run_id: "root".into(),
                id: "1".into(),
                command: "test".into(),
                exit_code: Some(1),
                output: None,
            }
        ));
        assert!(events.record(
            "root",
            Finished {
                run_id: "root".into(),
                account_id: None,
                thread_id: None,
                usage: None,
            }
        ));
        assert_eq!(events.commands.len(), 1);
        assert_eq!(events.commands["1"], Some(1));
        assert!(events.error.is_none());
    }
}
