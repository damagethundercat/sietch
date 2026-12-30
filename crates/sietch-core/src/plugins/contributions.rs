use super::*;

impl Manifest {
    pub(super) fn prepare_contributions(&mut self, dir: &Path) -> Result<()> {
        self.prepare_stage_three(dir)?;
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

fn bounded(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= max
}
fn optional(text: &Option<String>, max: usize) -> bool {
    text.as_ref().is_none_or(|s| s.chars().count() <= max)
}
fn icon_ok(icon: &Option<String>) -> bool {
    icon.as_ref()
        .is_none_or(|s| s.len() <= 32 && valid_plugin_id(s))
}
fn present(text: &Option<String>) -> bool {
    text.as_ref().is_some_and(|s| !s.trim().is_empty())
}

impl Manifest {
    fn prepare_stage_three(&mut self, dir: &Path) -> Result<()> {
        let mut ids = std::collections::HashSet::new();
        let panel_ok = |id: &Option<String>| {
            id.as_ref()
                .is_none_or(|id| self.panels.iter().any(|p| p.id == *id))
        };
        ensure!(self.card_renderers.len() <= 4, "Too many card renderers");
        for r in &mut self.card_renderers {
            ensure!(
                valid_plugin_id(&r.id) && ids.insert(r.id.clone()),
                "Invalid or duplicate card renderer id"
            );
            ensure!(
                bounded(&r.title, 60) && safe_asset(&r.entry),
                "Invalid renderer title or entry"
            );
            let file = dir
                .join(&r.entry)
                .canonicalize()
                .context("Missing renderer entry")?;
            ensure!(
                file.starts_with(dir.canonicalize()?)
                    && file.is_file()
                    && file
                        .extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "html" | "htm")),
                "Invalid renderer HTML file"
            );
            let m = &r.r#match;
            let lists = [
                &m.mime_types,
                &m.extensions,
                &m.recipe_plugin_ids,
                &m.recipe_methods,
            ];
            ensure!(
                !m.media_kinds.is_empty() || lists.iter().any(|v| !v.is_empty()),
                "Missing renderer match"
            );
            ensure!(
                lists
                    .iter()
                    .all(|v| v.len() <= 16 && v.iter().all(|s| !s.trim().is_empty())),
                "Invalid renderer match list"
            );
            let token = |s: &str| {
                s.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || b"!#$&^_.+-".contains(&b)
                })
            };
            ensure!(
                m.mime_types.iter().all(|s| s
                    .split_once('/')
                    .is_some_and(|(a, b)| !a.is_empty() && token(a) && token(b)))
                    && m.extensions.iter().all(|s| !s.starts_with('.') && token(s)),
                "Invalid renderer MIME or extension"
            );
            r.priority = r.priority.clamp(-100, 100);
            r.plugin_id = self.id.clone();
            r.renderer_id = std::mem::take(&mut r.id);
            r.id = format!("card-renderer:{}:{}", self.id, r.renderer_id);
        }
        ids.clear();
        let mut names = std::collections::HashSet::new();
        ensure!(self.slash_commands.len() <= 12, "Too many slash commands");
        for c in &mut self.slash_commands {
            ensure!(
                valid_plugin_id(&c.id) && ids.insert(c.id.clone()),
                "Invalid or duplicate slash command id"
            );
            ensure!(
                !c.name.is_empty()
                    && c.name.len() <= 32
                    && !matches!(c.name.as_str(), "compact" | "blind" | "creator")
                    && c.name
                        .bytes()
                        .enumerate()
                        .all(|(i, b)| b.is_ascii_lowercase()
                            || b.is_ascii_digit()
                            || (i > 0 && matches!(b, b'-' | b'_')))
                    && names.insert(c.name.clone()),
                "Invalid or duplicate slash command name"
            );
            ensure!(
                bounded(&c.label, 60)
                    && optional(&c.description, 140)
                    && optional(&c.argument_hint, 60)
                    && icon_ok(&c.icon)
                    && panel_ok(&c.panel_id)
                    && optional(&c.prompt_template, 2000),
                "Invalid slash command"
            );
            match c.mode {
                PluginSlashCommandMode::Prompt => {
                    ensure!(present(&c.prompt_template), "Missing promptTemplate")
                }
                PluginSlashCommandMode::Action => {
                    ensure!(present(&c.backend_action), "Missing backendAction")
                }
                PluginSlashCommandMode::Panel => ensure!(c.panel_id.is_some(), "Missing panelId"),
            }
            c.plugin_id = self.id.clone();
            c.command_id = std::mem::take(&mut c.id);
            c.id = format!("slash:{}:{}", self.id, c.command_id);
        }
        ids.clear();
        ensure!(
            self.composer_controls.len() <= 4,
            "Too many composer controls"
        );
        for c in &mut self.composer_controls {
            ensure!(
                valid_plugin_id(&c.id) && ids.insert(c.id.clone()),
                "Invalid or duplicate composer control id"
            );
            ensure!(
                bounded(&c.label, 32)
                    && optional(&c.tooltip, 140)
                    && icon_ok(&c.icon)
                    && optional(&c.prompt_prefix, 400)
                    && panel_ok(&c.panel_id),
                "Invalid composer control"
            );
            let mut values = std::collections::HashSet::new();
            ensure!(
                c.options.len() <= 16
                    && c.options.iter().all(|o| bounded(&o.value, 48)
                        && values.insert(&o.value)
                        && bounded(&o.label, 40)
                        && optional(&o.prompt_prefix, 400)),
                "Invalid composer options"
            );
            let active = present(&c.backend_action) || present(&c.prompt_prefix);
            match c.kind {
                PluginComposerControlKind::Select => ensure!(
                    !values.is_empty()
                        && c.default_value.as_ref().is_none_or(|v| values.contains(v)),
                    "Missing options or invalid defaultValue"
                ),
                PluginComposerControlKind::Toggle => ensure!(active, "Missing toggle behavior"),
                PluginComposerControlKind::Action => {
                    ensure!(active || c.panel_id.is_some(), "Missing action behavior")
                }
            }
            c.plugin_id = self.id.clone();
            c.control_id = std::mem::take(&mut c.id);
            c.id = format!("composer-control:{}:{}", self.id, c.control_id);
        }
        ids.clear();
        ensure!(self.hooks.len() <= 8, "Too many hooks");
        ensure!(
            self.hooks.is_empty() || self.backend.kind == "stdio-jsonrpc",
            "Hooks require stdio-jsonrpc, unavailable on ui-only plugins"
        );
        for h in &mut self.hooks {
            ensure!(
                valid_plugin_id(&h.id) && ids.insert(h.id.clone()) && !h.action.trim().is_empty(),
                "Invalid hook id or action"
            );
            let (default, max) = if h.event == PluginHookEvent::BeforeCommit {
                (1500, 3000)
            } else {
                (3000, 5000)
            };
            h.timeout_ms = Some(h.timeout_ms.unwrap_or(default).clamp(100, max));
            h.plugin_id = self.id.clone();
            h.hook_id = std::mem::take(&mut h.id);
            h.id = format!("hook:{}:{}", self.id, h.hook_id);
        }
        self.hooks.sort_by(|a, b| a.hook_id.cmp(&b.hook_id));
        Ok(())
    }
}
