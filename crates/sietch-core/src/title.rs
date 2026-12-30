use crate::{bridge::Backend, codex, settings, AgentProvider, AppSettings};
use anyhow::{ensure, Context, Result};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::{timeout_at, Instant},
};

pub fn pick_title_model(provider: AgentProvider, settings: &AppSettings) -> Option<String> {
    use AgentProvider::*;
    let (models, terms) = match provider {
        Acp => return None,
        Claude => (&settings.claude_models, &["haiku"][..]),
        Codex => (&settings.codex_models, &["luna", "mini"][..]),
        Antigravity => (&settings.agy_models, &["helium", "flash"][..]),
    };
    for term in terms {
        if let Some(m) = models.iter().find(|m| {
            m.slug.to_lowercase().contains(term) || m.display_name.to_lowercase().contains(term)
        }) {
            return Some(m.slug.clone());
        }
    }
    if provider == Claude {
        Some("haiku".into())
    } else {
        models.last().map(|m| m.slug.clone())
    }
}

pub fn clean_title(raw: &str) -> Option<String> {
    let line = raw.lines().find(|line| !line.trim().is_empty())?;
    let title = line
        .trim_matches(|c: char| c.is_whitespace() || "#*\"'\x60「」『』.".contains(c))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let title: String = title.chars().take(28).collect();
    (!title.is_empty()).then(|| title.trim_end().into())
}

fn codex_message(output: &str) -> Option<String> {
    output.lines().rev().find_map(|line| {
        let event: serde_json::Value = serde_json::from_str(line).ok()?;
        let item = &event["item"];
        if item["type"] == "agent_message" && event["type"] == "item.completed" {
            item["text"].as_str().map(str::to_owned)
        } else {
            None
        }
    })
}

pub async fn generate(
    app: &Backend,
    space_dir: &str,
    provider: AgentProvider,
    prompt: &str,
    response_snippet: Option<&str>,
) -> Result<String> {
    use AgentProvider::*;
    if provider == Acp || !app.settings.config()?.harness.auto_ai_title {
        let text = prompt
            .split_whitespace()
            .filter(|w| !w.starts_with(['@', '/']) && !w.contains("://") && !w.starts_with("www."))
            .collect::<Vec<_>>()
            .join(" ");
        let title = text.chars().take(36).collect::<String>();
        let title =
            title.trim_end_matches(|ch: char| ch.is_whitespace() || ch.is_ascii_punctuation());
        return Ok(if title.is_empty() {
            "새 대화"
        } else {
            title
        }
        .into());
    }
    ensure!(
        !app.store.board(space_dir)?.local_only,
        "로컬 전용 Space에서는 자동 제목 생성을 사용할 수 없습니다"
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    let cfg = timeout_at(deadline, app.settings.get())
        .await
        .context("Title request timed out")??;
    let model = pick_title_model(provider, &cfg);
    let input = format!(
        "Write one short title (max 24 chars, same language as the user, no quotes or punctuation) summarizing this creative request.\nUser: {}\nAssistant: {}",
        prompt.chars().take(400).collect::<String>(),
        response_snippet.unwrap_or_default().chars().take(300).collect::<String>()
    );
    #[cfg(windows)]
    ensure!(
        provider != Claude || !cfg.claude_path.to_ascii_lowercase().ends_with(".ps1"),
        "Claude title generation requires a CLI that preserves empty arguments"
    );
    let mut cmd = match provider {
        Acp => unreachable!(),
        Claude => settings::claude_command(&cfg.claude_path),
        Codex => settings::command(&cfg.codex_path),
        Antigravity => {
            let mut cmd = tokio::process::Command::new(settings::resolve_agy(&cfg.agy_path));
            #[cfg(windows)]
            cmd.creation_flags(0x08000000);
            #[cfg(unix)]
            cmd.process_group(0);
            cmd
        }
    };
    cfg.accounts
        .iter()
        .find(|a| a.provider == provider && a.is_default == Some(true))
        .context("Missing default account")?
        .apply_agent(&mut cmd, app.settings.dir(), cfg.harness.isolate_cli)?;
    if provider == Claude && cfg.harness.isolate_cli {
        let mut argv = vec![];
        crate::claude::isolate_args(&mut argv, false);
        cmd.args(argv);
    }
    match provider {
        Claude => cmd
            .args([
                "-p",
                "--output-format",
                "text",
                "--no-session-persistence",
                "--tools",
            ])
            .arg(""),
        Codex => cmd.args([
            "exec",
            "--json",
            "--sandbox",
            "read-only",
            "--ephemeral",
            "--skip-git-repo-check",
        ]),
        Acp => unreachable!(),
        Antigravity => cmd.args(["--mode", "plan", "--disable-slash-commands", "--no-server"]),
    };
    if let Some(m) = model {
        cmd.arg("--model").arg(m);
    }
    if provider == Codex {
        cmd.arg("-");
    }
    if provider == Antigravity {
        cmd.arg("-p").arg(&input);
    }
    let mut child = cmd
        .env_remove("OPENAI_API_KEY")
        .env_remove("GOOGLE_API_KEY")
        .env_remove("GEMINI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .env_remove("CLAUDE_CODE_OAUTH_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let result = timeout_at(deadline, async {
        let mut stdin = child.stdin.take().unwrap();
        if provider != Antigravity {
            stdin.write_all(input.as_bytes()).await?;
        }
        drop(stdin);
        let mut output = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .take(1024 * 1024)
            .read_to_string(&mut output)
            .await?;
        ensure!(child.wait().await?.success(), "Title command failed");
        Ok::<_, anyhow::Error>(output)
    })
    .await;
    if !matches!(result, Ok(Ok(_))) {
        codex::stop(&mut child).await;
    }
    let output = result.context("Title request timed out")??;
    let text = if provider == Codex {
        codex_message(&output).context("Missing title message")?
    } else {
        output
    };
    clean_title(&text).context("Empty title")
}
