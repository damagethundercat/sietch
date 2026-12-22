use sietch_core::{
    bridge::Backend,
    settings::Settings,
    store::{list_spaces as scan, Store},
    *,
};
use std::{path::PathBuf, sync::Arc};
use tauri::{Emitter, Manager, State};
#[tauri::command]
fn get_plugin_panel_session(
    app: State<'_, Arc<Backend>>,
    plugin_id: String,
    panel_id: String,
) -> Result<PluginPanelSessionInfo, String> {
    app.panel_session(&plugin_id, &panel_id)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn get_panel_storage(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    plugin_id: String,
    scope: Option<String>,
) -> Result<std::collections::HashMap<String, serde_json::Value>, String> {
    app.panel_storage(&space_dir, &plugin_id, scope.as_deref(), None)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn set_panel_storage(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    plugin_id: String,
    key: String,
    value: serde_json::Value,
    scope: Option<String>,
) -> Result<(), String> {
    app.panel_storage(&space_dir, &plugin_id, scope.as_deref(), Some((key, value)))
        .map(|_| ())
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn list_plugin_docs(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    plugin_id: String,
) -> Result<Vec<String>, String> {
    app.list_plugin_docs(&space_dir, &plugin_id)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn read_plugin_doc(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    plugin_id: String,
    path: String,
) -> Result<Option<PluginDocSnapshot>, String> {
    app.read_plugin_doc(&space_dir, &plugin_id, &path)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn write_plugin_doc(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    plugin_id: String,
    path: String,
    content: String,
    expected_revision: Option<String>,
) -> Result<PluginDocSnapshot, String> {
    app.write_plugin_doc(
        &space_dir,
        &plugin_id,
        &path,
        &content,
        expected_revision.as_deref(),
    )
    .map_err(|e| e.to_string())
}
#[tauri::command]
fn watch_space_docs(app: State<'_, Arc<Backend>>, space_dir: String) -> Result<(), String> {
    app.watch_space_docs(&space_dir).map_err(|e| e.to_string())
}
#[tauri::command]
fn report_panel_diagnostics(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    plugin_id: String,
    panel_id: String,
    doc_path: Option<String>,
    ok: bool,
    errors: Vec<String>,
    fps: Option<f64>,
    uniforms: Option<serde_json::Value>,
) -> Result<(), String> {
    app.report_panel_diagnostics(PanelDiagnosticsReport {
        space_dir,
        plugin_id,
        panel_id,
        doc_path,
        ok,
        errors,
        fps,
        uniforms,
        updated_at: String::new(),
    });
    Ok(())
}
#[tauri::command]
async fn get_provider_usage(app: State<'_, Arc<Backend>>) -> Result<UsageSnapshot, String> {
    let backend = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || backend.settings.usage())
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn repair_thumbnail(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    artifact_id: String,
) -> Result<Option<String>, String> {
    let backend = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        backend.store.repair_thumbnail(&space_dir, &artifact_id)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}
#[tauri::command]
async fn get_settings(app: State<'_, Arc<Backend>>) -> Result<AppSettings, String> {
    async { app.settings.get().await }
        .await
        .map_err(|e: anyhow::Error| e.to_string())
}
#[tauri::command]
async fn update_settings(
    app: State<'_, Arc<Backend>>,
    update: SettingsUpdate,
) -> Result<AppSettings, String> {
    async {
        app.settings.update(update)?;
        app.settings.get().await
    }
    .await
    .map_err(|e: anyhow::Error| e.to_string())
}
#[tauri::command]
async fn list_spaces(app: State<'_, Arc<Backend>>) -> Result<Vec<SpaceSummary>, String> {
    async {
        let c = app.settings.config()?;
        scan(c.spaces_root.as_ref(), c.recent)
    }
    .await
    .map_err(|e: anyhow::Error| e.to_string())
}
#[tauri::command]
async fn create_space(
    app: State<'_, Arc<Backend>>,
    title: String,
    custom_dir: Option<String>,
) -> Result<SpaceBoard, String> {
    async {
        let name = title.trim();
        anyhow::ensure!(
            !name.is_empty() && !matches!(name, "." | "..") && !name.contains(['/', '\\', ':']),
            "Invalid space name"
        );
        let p = match custom_dir.filter(|s| !s.is_empty()) {
            Some(p) => PathBuf::from(p),
            None => PathBuf::from(app.settings.config()?.spaces_root).join(name),
        };
        let b = app.store.open(&p, Some(title))?;
        app.settings.remember(&b.space_dir)?;
        Ok(b)
    }
    .await
    .map_err(|e: anyhow::Error| e.to_string())
}
#[tauri::command]
async fn open_space(app: State<'_, Arc<Backend>>, space_dir: String) -> Result<SpaceBoard, String> {
    async {
        let b = app.store.open(space_dir.as_ref(), None)?;
        app.settings.remember(&b.space_dir)?;
        Ok(b)
    }
    .await
    .map_err(|e: anyhow::Error| e.to_string())
}
#[tauri::command]
async fn rename_space(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    title: String,
) -> Result<SpaceBoard, String> {
    async {
        app.store.update(&space_dir, |b| {
            anyhow::ensure!(!title.trim().is_empty(), "Empty title");
            b.title = title;
            Ok(b.clone())
        })
    }
    .await
    .map_err(|e: anyhow::Error| e.to_string())
}
#[tauri::command]
async fn set_space_local_only(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    local_only: bool,
) -> Result<SpaceBoard, String> {
    app.store
        .set_local_only(&space_dir, local_only)
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn get_board(app: State<'_, Arc<Backend>>, space_dir: String) -> Result<SpaceBoard, String> {
    async { app.store.board(&space_dir) }
        .await
        .map_err(|e: anyhow::Error| e.to_string())
}
#[tauri::command]
async fn import_files(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    paths: Vec<String>,
    x: Option<f64>,
    y: Option<f64>,
) -> Result<Vec<CanvasArtifact>, String> {
    async {
        paths
            .into_iter()
            .map(|p| {
                app.store.file(
                    &space_dir,
                    p.as_ref(),
                    Import {
                        x,
                        y,
                        ..Default::default()
                    },
                )
            })
            .collect::<anyhow::Result<Vec<_>>>()
    }
    .await
    .map_err(|e: anyhow::Error| e.to_string())
}
#[tauri::command]
async fn import_bytes(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    filename: String,
    mime_type: String,
    bytes_base64: String,
    x: Option<f64>,
    y: Option<f64>,
    media_kind: Option<MediaKind>,
    parent_ids: Option<Vec<String>>,
    mask_for_id: Option<String>,
    label: Option<String>,
) -> Result<CanvasArtifact, String> {
    async {
        app.store.bytes(
            &space_dir,
            filename,
            mime_type,
            bytes_base64,
            Import {
                x,
                y,
                media_kind,
                parent_ids,
                mask_for_id,
                label,
                recipe: None,
            },
        )
    }
    .await
    .map_err(|e: anyhow::Error| e.to_string())
}
#[tauri::command]
async fn move_artifacts(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    moves: Vec<Move>,
) -> Result<SpaceBoard, String> {
    async { app.store.edit(&space_dir, false, moves, vec![]) }
        .await
        .map_err(|e: anyhow::Error| e.to_string())
}
#[tauri::command]
async fn delete_artifacts(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    ids: Vec<String>,
) -> Result<SpaceBoard, String> {
    async { app.store.edit(&space_dir, false, vec![], ids) }
        .await
        .map_err(|e: anyhow::Error| e.to_string())
}
#[tauri::command]
async fn move_notes(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    moves: Vec<Move>,
) -> Result<SpaceBoard, String> {
    async { app.store.edit(&space_dir, true, moves, vec![]) }
        .await
        .map_err(|e: anyhow::Error| e.to_string())
}
#[tauri::command]
async fn delete_notes(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    ids: Vec<String>,
) -> Result<SpaceBoard, String> {
    async { app.store.edit(&space_dir, true, vec![], ids) }
        .await
        .map_err(|e: anyhow::Error| e.to_string())
}
#[tauri::command]
async fn upsert_note(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    id: Option<String>,
    text: String,
    x: f64,
    y: f64,
    w: Option<f64>,
    h: Option<f64>,
) -> Result<CanvasNote, String> {
    async {
        app.store.note(
            &space_dir,
            Move {
                id: id.unwrap_or_default(),
                x,
                y,
                w,
                h,
            },
            text,
        )
    }
    .await
    .map_err(|e: anyhow::Error| e.to_string())
}
#[tauri::command]
async fn sync_selection(
    handle: tauri::AppHandle,
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    selection: SelectionSnapshot,
) -> Result<(), String> {
    app.store
        .select(&space_dir, selection.clone())
        .map_err(|e| e.to_string())?;
    handle
        .emit(
            "sietch:selection-changed",
            SelectionChangedEvent {
                space_dir,
                selection,
            },
        )
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_selection(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
) -> Result<SelectionSnapshot, String> {
    app.store.selection(&space_dir).map_err(|e| e.to_string())
}
#[tauri::command]
async fn list_run_logs(space_dir: String) -> Result<Vec<RunLogEntry>, String> {
    runs::list(&space_dir).map_err(|e| e.to_string())
}
#[tauri::command]
async fn get_run_log(space_dir: String, run_id: String) -> Result<RunLogEntry, String> {
    runs::get(&space_dir, &run_id).map_err(|e| e.to_string())
}
#[tauri::command]
async fn get_sessions(space_dir: String) -> Result<Option<serde_json::Value>, String> {
    runs::read_sessions(&space_dir).map_err(|e| e.to_string())
}
#[tauri::command]
async fn save_sessions(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    data: serde_json::Value,
) -> Result<(), String> {
    runs::write_sessions(&space_dir, &data, &app.token).map_err(|e| e.to_string())
}
#[tauri::command]
async fn list_workspace_files(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
) -> Result<Vec<WorkspaceFileEntry>, String> {
    app.store
        .list_workspace_files(&space_dir)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_workspaces(space_dir: String) -> Result<Option<serde_json::Value>, String> {
    store::read_workspaces(&space_dir).map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_workspaces(space_dir: String, data: serde_json::Value) -> Result<(), String> {
    store::write_workspaces(&space_dir, &data).map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_space_skills(space_dir: String) -> Result<Vec<SpaceSkillEntry>, String> {
    store::list_space_skills(&space_dir).map_err(|e| e.to_string())
}

#[tauri::command]
async fn open_space_skills_folder(space_dir: String) -> Result<String, String> {
    let path = store::ensure_space_skills_dir(&space_dir).map_err(|e| e.to_string())?;
    let opener = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(opener)
        .arg(&path)
        .spawn()
        .map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(path)
}

fn panel_label(id: &str, instance_id: Option<&str>) -> Result<String, String> {
    let valid = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    };
    if !valid(id)
        && !id
            .strip_prefix("plugin:")
            .and_then(|rest| rest.split_once(':'))
            .is_some_and(|(plugin, panel)| valid(plugin) && valid(panel))
    {
        return Err("Invalid panel ID".into());
    }
    match instance_id {
        None => Ok(format!("panel-{id}")),
        Some(inst) if valid(inst) => Ok(format!("panel-{id}--{inst}")),
        Some(_) => Err("Invalid instance ID".into()),
    }
}

fn encode_space(dir: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in dir.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            write!(out, "%{b:02X}").unwrap();
        }
    }
    out
}

fn apply_platform_chrome<'a, R: tauri::Runtime, M: tauri::Manager<R>>(
    builder: tauri::WebviewWindowBuilder<'a, R, M>,
) -> tauri::WebviewWindowBuilder<'a, R, M> {
    #[cfg(target_os = "macos")]
    {
        builder
            .decorations(true)
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .hidden_title(true)
    }
    #[cfg(not(target_os = "macos"))]
    {
        builder.decorations(false)
    }
}

#[tauri::command]
async fn open_panel_window(
    handle: tauri::AppHandle,
    panel_id: String,
    instance_id: Option<String>,
    title: String,
    space_dir: String,
    width: Option<f64>,
    height: Option<f64>,
    x: Option<f64>,
    y: Option<f64>,
) -> Result<serde_json::Value, String> {
    let label = panel_label(&panel_id, instance_id.as_deref())?;
    let event = PanelWindowEvent {
        instance_id,
        panel_id,
        window_label: label.clone(),
        open: true,
    };
    if let Some(win) = handle.get_webview_window(&label) {
        win.unminimize().map_err(|e| e.to_string())?;
        win.set_focus().map_err(|e| e.to_string())?;
    } else {
        let mut path = format!(
            "index.html?popout={}&space={}",
            encode_space(&event.panel_id),
            encode_space(&space_dir)
        );
        if let Some(inst) = &event.instance_id {
            path.push_str("&instance=");
            path.push_str(&encode_space(inst));
        }
        let mut builder = apply_platform_chrome(
            tauri::WebviewWindowBuilder::new(
                &handle,
                &label,
                tauri::WebviewUrl::App(PathBuf::from(path)),
            )
            .title(&title)
            .inner_size(width.unwrap_or(960.0), height.unwrap_or(720.0))
            .min_inner_size(360.0, 320.0)
            .shadow(true)
            .background_color(tauri::window::Color(0x18, 0x18, 0x1b, 0xff)),
        );
        if let (Some(px), Some(py)) = (x, y) {
            if px.is_finite() && py.is_finite() {
                builder = builder.position(px, py);
            }
        }
        if let Some(icon) = handle.default_window_icon() {
            builder = builder.icon(icon.clone()).map_err(|e| e.to_string())?;
        }
        let win = builder.build().map_err(|e| e.to_string())?;
        let closed = PanelWindowEvent {
            open: false,
            ..event.clone()
        };
        let app = handle.clone();
        win.on_window_event(move |e| {
            if matches!(e, tauri::WindowEvent::Destroyed) {
                let _ = app.emit("sietch:panel-window", &closed);
            }
        });
    }
    handle
        .emit("sietch:panel-window", event)
        .map_err(|e| e.to_string())?;
    Ok(serde_json::json!({"windowLabel": label}))
}

#[tauri::command]
async fn close_panel_window(
    handle: tauri::AppHandle,
    panel_id: String,
    instance_id: Option<String>,
) -> Result<(), String> {
    if let Some(win) = handle.get_webview_window(&panel_label(&panel_id, instance_id.as_deref())?) {
        win.close().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
async fn broadcast_active_space(handle: tauri::AppHandle, space_dir: String) -> Result<(), String> {
    handle
        .emit("sietch:space-changed", SpaceChangedEvent { space_dir })
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn broadcast_focus_artifact(
    handle: tauri::AppHandle,
    space_dir: String,
    artifact_id: String,
) -> Result<(), String> {
    handle
        .emit(
            "sietch:focus-artifact",
            FocusArtifactEvent {
                space_dir,
                artifact_id,
            },
        )
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn generate_image(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    model_id: String,
    prompt: String,
    aspect_ratio: Option<String>,
    image_size: Option<String>,
    parent_ids: Option<Vec<String>>,
    target_x: Option<f64>,
    target_y: Option<f64>,
    params: Option<serde_json::Value>,
    job_id: Option<String>,
) -> Result<CanvasArtifact, String> {
    async {
        app.generate(
            &space_dir,
            Generate {
                guide_rev: None,
                model_id: Some(model_id),
                prompt,
                aspect_ratio,
                image_size,
                parent_ids,
                target_x,
                target_y,
                params,
                job_id,
                stage: None,
                summary: None,
            },
            false,
        )
        .await
    }
    .await
    .map_err(|e: anyhow::Error| e.to_string())
}
#[tauri::command]
async fn run_agent(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    prompt: String,
    thread_id: Option<String>,
    selection: SelectionSnapshot,
    model: Option<String>,
    reasoning_effort: Option<String>,
    provider: Option<AgentProvider>,
    access_mode: Option<AgentAccessMode>,
) -> Result<serde_json::Value, String> {
    let options = AgentRunOptions {
        provider,
        model,
        reasoning_effort,
        access_mode,
    };
    let id = app
        .inner()
        .run(space_dir, prompt, thread_id, selection, options)
        .map_err(|e| e.to_string())?;
    Ok(serde_json::json!({"runId": id}))
}
#[tauri::command]
async fn cancel_agent(app: State<'_, Arc<Backend>>, run_id: String) -> Result<(), String> {
    async {
        app.cancel(&run_id);
        Ok(())
    }
    .await
    .map_err(|e: anyhow::Error| e.to_string())
}

#[tauri::command]
fn get_plugin_panel_url(
    app: State<'_, Arc<Backend>>,
    plugin_id: String,
    panel_id: String,
) -> Result<String, String> {
    app.panel_url(&plugin_id, &panel_id)
}
#[tauri::command]
async fn list_plugins(
    app: State<'_, Arc<Backend>>,
    startup: State<'_, Arc<tauri::async_runtime::Mutex<()>>>,
) -> Result<Vec<PluginInfo>, String> {
    // The initial snapshot authorizes the dock to discard unavailable saved tiles.
    let _ready = startup.lock().await;
    Ok(app.plugins.list())
}
#[tauri::command]
async fn install_plugin(app: State<'_, Arc<Backend>>, path: PathBuf) -> Result<PluginInfo, String> {
    app.plugins.install(&path).await.map_err(|e| e.to_string())
}
#[tauri::command]
async fn remove_plugin(app: State<'_, Arc<Backend>>, plugin_id: String) -> Result<(), String> {
    app.plugins
        .remove(&plugin_id)
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn set_plugin_enabled(
    app: State<'_, Arc<Backend>>,
    plugin_id: String,
    enabled: bool,
) -> Result<PluginInfo, String> {
    app.plugins
        .set_enabled(&plugin_id, enabled)
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn reload_plugin(
    app: State<'_, Arc<Backend>>,
    plugin_id: String,
) -> Result<PluginInfo, String> {
    app.plugins
        .reload(&plugin_id)
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn update_plugin_config(
    app: State<'_, Arc<Backend>>,
    plugin_id: String,
    config: serde_json::Value,
) -> Result<PluginInfo, String> {
    app.plugins
        .update_config(&plugin_id, config)
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn get_plugin_logs(
    app: State<'_, Arc<Backend>>,
    plugin_id: String,
) -> Result<Vec<String>, String> {
    app.plugins.logs(&plugin_id).map_err(|e| e.to_string())
}
#[tauri::command]
async fn run_plugin_action(
    app: State<'_, Arc<Backend>>,
    plugin_id: String,
    action: String,
    params: Option<serde_json::Value>,
    space_dir: Option<String>,
) -> Result<serde_json::Value, String> {
    app.plugins
        .run_action(
            &plugin_id,
            &action,
            params.unwrap_or_else(|| serde_json::json!({})),
            space_dir,
        )
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn cancel_plugin_job(
    app: State<'_, Arc<Backend>>,
    plugin_id: String,
    job_id: String,
) -> Result<(), String> {
    app.plugins
        .cancel_job(&plugin_id, &job_id)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let board = app.handle().clone();
            let agent = board.clone();
            let changes = board.clone();
            let progress = board.clone();
            let store = Store::new(Arc::new(move |b| {
                let _ = board.emit("sietch:board-changed", &b);
            }));
            let backend = tauri::async_runtime::block_on(Backend::start_with_callbacks(
                store,
                Settings::home()?,
                Arc::new(move |e| {
                    let _ = agent.emit("sietch:agent-event", &e);
                }),
                Arc::new(move |list| {
                    let _ = changes.emit("sietch:plugins-changed", list);
                }),
                Arc::new(move |event| {
                    let _ = progress.emit("sietch:plugin-progress", event);
                }),
            ))?;
            let docs = app.handle().clone();
            let snapshot = docs.clone();
            let gpu = docs.clone();
            let _ = backend.panels.changed.set(Arc::new(move |event| {
                let _ = docs.emit("sietch:plugin-doc-changed", event);
            }));
            let _ = backend.panels.request.set(Arc::new(move |event| {
                let _ = snapshot.emit("sietch:panel-snapshot-request", event);
            }));
            *backend.plugins.gpu.lock().unwrap() = Some(Arc::new(move |event| {
                let _ = gpu.emit("sietch:gpu-busy", event);
            }));
            let plugins = backend.plugins.clone();
            let startup = Arc::new(tauri::async_runtime::Mutex::new(()));
            let starting = startup.clone().try_lock_owned().unwrap();
            app.manage(startup);
            tauri::async_runtime::spawn(async move {
                plugins.start_all().await;
                drop(starting);
            });
            app.manage(backend);
            let main = if let Some(win) = app.get_webview_window("main") {
                Some(win)
            } else if let Some(cfg) = app.config().app.windows.first() {
                let mut builder = apply_platform_chrome(tauri::WebviewWindowBuilder::from_config(
                    app.handle(),
                    cfg,
                )?);
                if let Some(icon) = app.default_window_icon() {
                    builder = builder.icon(icon.clone())?;
                }
                Some(builder.build()?)
            } else {
                None
            };
            if let Some(main) = main {
                let handle = app.handle().clone();
                main.on_window_event(move |e| {
                    if matches!(e, tauri::WindowEvent::CloseRequested { .. }) {
                        for (label, win) in handle.webview_windows() {
                            if label.starts_with("panel-") {
                                let _ = win.close();
                            }
                        }
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_plugin_panel_session,
            get_panel_storage,
            set_panel_storage,
            list_plugin_docs,
            read_plugin_doc,
            write_plugin_doc,
            watch_space_docs,
            report_panel_diagnostics,
            get_plugin_panel_url,
            list_plugins,
            install_plugin,
            remove_plugin,
            set_plugin_enabled,
            reload_plugin,
            update_plugin_config,
            get_plugin_logs,
            run_plugin_action,
            cancel_plugin_job,
            get_provider_usage,
            repair_thumbnail,
            get_settings,
            update_settings,
            list_spaces,
            create_space,
            open_space,
            rename_space,
            set_space_local_only,
            get_board,
            import_files,
            import_bytes,
            move_artifacts,
            delete_artifacts,
            move_notes,
            delete_notes,
            upsert_note,
            sync_selection,
            get_selection,
            list_run_logs,
            get_run_log,
            get_sessions,
            save_sessions,
            get_workspaces,
            save_workspaces,
            list_space_skills,
            open_space_skills_folder,
            list_workspace_files,
            open_panel_window,
            close_panel_window,
            broadcast_active_space,
            broadcast_focus_artifact,
            generate_image,
            run_agent,
            cancel_agent
        ])
        .build(tauri::generate_context!())
        .expect("Sietch startup failed")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                let backend = app.state::<Arc<Backend>>();
                backend.cancel_all();
                tauri::async_runtime::block_on(backend.plugins.stop_all());
            }
        });
}

#[test]
fn panel_identifiers_and_paths() {
    assert_eq!(
        panel_label("canvas", Some("a-B_2")).unwrap(),
        "panel-canvas--a-B_2"
    );
    assert_eq!(
        panel_label("plugin:a:view", Some("2")).unwrap(),
        "panel-plugin:a:view--2"
    );
    for inst in ["", " ", "a:b", "../x", "x&y", "a.b", "x\n"] {
        assert!(panel_label("canvas", Some(inst)).is_err());
    }
    assert_eq!(panel_label("a-B_2", None).unwrap(), "panel-a-B_2");
    assert_eq!(
        panel_label("plugin:a-B_2:ui", None).unwrap(),
        "panel-plugin:a-B_2:ui"
    );
    for bad in [
        "plugin:a:",
        "plugin::ui",
        "plugin:a:b:c",
        "",
        "a&b",
        "a/b",
        "a.b",
        "a?",
    ] {
        assert!(panel_label(bad, None).is_err());
    }
    assert_eq!(
        encode_space(r"D:\A b&+#%/한~"),
        "D%3A%5CA%20b%26%2B%23%25%2F%ED%95%9C~"
    );
}
