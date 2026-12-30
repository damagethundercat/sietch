use super::*;

impl Manifest {
    pub(super) fn prepare_contributions(&mut self) -> Result<()> {
        ensure!(self.card_actions.len() <= 16, "Too many card actions");
        let mut ids = std::collections::HashSet::new();
        for a in &mut self.card_actions {
            ensure!(
                valid_plugin_id(&a.id) && ids.insert(a.id.clone()),
                "Invalid or duplicate card action id"
            );
            ensure!(!a.label.trim().is_empty(), "Missing card action label");
            if let Some(icon) = &a.icon {
                ensure!(
                    icon.len() <= 32 && valid_plugin_id(icon),
                    "Invalid card action icon"
                );
            }
            if let Some(panel) = &a.panel_id {
                ensure!(
                    self.panels.iter().any(|p| &p.id == panel),
                    "Unknown card action panel"
                );
            }
            if let Some(prompt) = &a.prompt_template {
                ensure!(
                    !prompt.trim().is_empty() && prompt.chars().count() <= 2000,
                    "Invalid promptTemplate"
                );
            }
            match a.mode {
                PluginCardActionMode::Action => ensure!(
                    a.backend_action
                        .as_ref()
                        .is_some_and(|s| !s.trim().is_empty()),
                    "Missing backendAction"
                ),
                PluginCardActionMode::Panel => ensure!(a.panel_id.is_some(), "Missing panelId"),
                PluginCardActionMode::Prompt => {
                    ensure!(a.prompt_template.is_some(), "Missing promptTemplate")
                }
            }
            if a.targets.is_empty() {
                a.targets.push(PluginCardTarget::Any);
            }
            a.plugin_id = self.id.clone();
            a.action_id = std::mem::take(&mut a.id);
            a.id = format!("card-action:{}:{}", self.id, a.action_id);
        }

        ensure!(self.themes.len() <= 8, "Too many themes");
        ids.clear();
        for t in &mut self.themes {
            ensure!(
                valid_plugin_id(&t.id) && ids.insert(t.id.clone()),
                "Invalid or duplicate theme id"
            );
            ensure!(
                !t.label.trim().is_empty() && t.label.chars().count() <= 60,
                "Invalid theme label"
            );
            ensure!(
                t.hint.as_ref().is_none_or(|s| s.chars().count() <= 100),
                "Invalid theme hint"
            );
            for (key, value) in &t.tokens {
                ensure!(
                    theme_token(key) && safe_value(value),
                    "Invalid theme token {key}"
                );
            }
            if let Some(p) = &t.preview {
                ensure!(
                    [&p.bg, &p.tile, &p.rim, &p.ink]
                        .iter()
                        .all(|s| preview_color(s)),
                    "Invalid theme preview color"
                );
            }
            t.plugin_id = self.id.clone();
            t.theme_id = std::mem::take(&mut t.id);
            t.id = format!("plugin:{}:{}", self.id, t.theme_id);
        }
        Ok(())
    }
}

fn theme_token(key: &str) -> bool {
    matches!(
        key,
        "--color-deep"
            | "--color-band"
            | "--color-sheet"
            | "--color-base"
            | "--color-layer-1"
            | "--color-layer-2"
            | "--color-layer-3"
            | "--color-composer"
            | "--color-fg"
            | "--color-fg-soft"
            | "--color-fg-muted"
            | "--color-fg-faint"
            | "--color-accent"
            | "--color-line"
            | "--color-line-2"
            | "--color-line-3"
            | "--mx-canvas-bg"
            | "--mx-canvas-dot"
            | "--mx-hover"
            | "--mx-active"
            | "--mx-border"
            | "--mx-border-strong"
            | "--mx-rail-rim"
            | "--mx-shadow"
            | "--mx-accent"
            | "--mx-accent-soft"
    )
}

fn safe_value(value: &str) -> bool {
    if value.trim().is_empty()
        || value.len() > 120
        || value.contains([';', '{', '}', '\\'])
        || value.chars().any(char::is_control)
    {
        return false;
    }
    let compact = value
        .split_whitespace()
        .collect::<String>()
        .to_ascii_lowercase();
    !["/*", "*/", "url(", "expression(", "@import", "javascript:"]
        .iter()
        .any(|bad| compact.contains(bad))
}

fn preview_color(value: &str) -> bool {
    if !safe_value(value) {
        return false;
    }
    let color = value.trim().to_ascii_lowercase();
    if let Some(hex) = color.strip_prefix('#') {
        return matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    let Some((name, args)) = color.split_once('(') else {
        return matches!(
            color.as_str(),
            "black" | "white" | "transparent" | "red" | "green" | "blue" | "gray" | "grey"
        );
    };
    let Some(args) = args.strip_suffix(')') else {
        return false;
    };
    if !matches!(name, "rgb" | "rgba" | "hsl" | "hsla" | "oklch" | "oklab") {
        return false;
    }
    let number = |s: &str| {
        let s = s.trim();
        s.strip_suffix('%')
            .unwrap_or(s)
            .parse::<f32>()
            .is_ok_and(f32::is_finite)
    };
    if args.contains(',') {
        let count = args.split(',').count();
        return matches!(count, 3 | 4) && args.split(',').all(number);
    }
    let (components, alpha) = args
        .split_once('/')
        .map_or((args, None), |(rgb, a)| (rgb, Some(a)));
    components.split_whitespace().count() == 3
        && components.split_whitespace().all(number)
        && alpha.is_none_or(number)
}
