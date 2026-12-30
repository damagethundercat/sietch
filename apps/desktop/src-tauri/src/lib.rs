mod traffic_lights;

use sietch_core::{
    bridge::Backend,
    settings::Settings,
    store::{list_spaces as scan, Store},
    terminal::TerminalManager,
    *,
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{Emitter, Manager, State};
#[tauri::command]
async fn spawn_terminal(
    app: tauri::AppHandle,
    terminals: State<'_, Arc<TerminalManager>>,
    id: Option<String>,
    cwd: String,
    cols: u16,
    rows: u16,
    shell: Option<String>,
) -> Result<TerminalInfo, String> {
    let output = app.clone();
    terminals
        .spawn(
            id,
            &cwd,
            cols,
            rows,
            shell.as_deref(),
            Arc::new(move |event| {
                let _ = output.emit("sietch:terminal-data", event);
            }),
            Arc::new(move |event| {
                let _ = app.emit("sietch:terminal-exit", event);
            }),
        )
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn write_terminal(
    terminals: State<'_, Arc<TerminalManager>>,
    id: String,
    data: String,
) -> Result<(), String> {
    terminals.write(&id, &data).map_err(|e| e.to_string())
}
#[tauri::command]
async fn resize_terminal(
    terminals: State<'_, Arc<TerminalManager>>,
    id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    terminals.resize(&id, cols, rows).map_err(|e| e.to_string())
}
#[tauri::command]
async fn close_terminal(
    terminals: State<'_, Arc<TerminalManager>>,
    id: String,
) -> Result<(), String> {
    terminals.close(&id);
    Ok(())
}
#[tauri::command]
fn get_plugin_card_renderer_session(
    app: State<'_, Arc<Backend>>,
    plugin_id: String,
    renderer_id: String,
) -> Result<PluginCardRendererSessionInfo, String> {
    app.card_renderer_session(&plugin_id, &renderer_id)
}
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
async fn add_provider_account(
    app: State<'_, Arc<Backend>>,
    provider: AgentProvider,
    label: String,
) -> Result<AppSettings, String> {
    app.settings
        .add_account(provider, label)
        .map_err(|e| e.to_string())?;
    get_settings(app).await
}
#[tauri::command]
async fn update_provider_account(
    app: State<'_, Arc<Backend>>,
    id: String,
    label: Option<String>,
    enabled: Option<bool>,
    is_default: Option<bool>,
) -> Result<AppSettings, String> {
    app.update_account(&id, label, enabled, is_default)
        .await
        .map_err(|e| e.to_string())?;
    get_settings(app).await
}
#[tauri::command]
async fn remove_provider_account(
    app: State<'_, Arc<Backend>>,
    id: String,
) -> Result<AppSettings, String> {
    app.remove_account(&id).await.map_err(|e| e.to_string())?;
    get_settings(app).await
}
#[tauri::command]
async fn upsert_agent_profile(
    app: State<'_, Arc<Backend>>,
    profile: AgentProfile,
) -> Result<AppSettings, String> {
    app.settings
        .upsert_profile(profile)
        .map_err(|e| e.to_string())?;
    get_settings(app).await
}
#[tauri::command]
async fn delete_agent_profile(
    app: State<'_, Arc<Backend>>,
    id: String,
) -> Result<AppSettings, String> {
    app.settings
        .delete_profile(&id)
        .map_err(|e| e.to_string())?;
    get_settings(app).await
}
#[tauri::command]
async fn login_account_oauth(
    app: State<'_, Arc<Backend>>,
    account_id: String,
) -> Result<ProviderAccountAuthStatus, String> {
    app.login_account_oauth(&account_id)
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn logout_account_oauth(
    app: State<'_, Arc<Backend>>,
    account_id: String,
) -> Result<ProviderAccountAuthStatus, String> {
    app.logout_account_oauth(&account_id)
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn get_accounts_auth(
    app: State<'_, Arc<Backend>>,
) -> Result<Vec<ProviderAccountAuthStatus>, String> {
    Ok(app.settings.get_accounts_auth().await)
}
#[tauri::command]
async fn get_accounts_usage(
    app: State<'_, Arc<Backend>>,
) -> Result<Vec<ProviderAccountUsage>, String> {
    let backend = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || backend.settings.get_accounts_usage())
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn get_provider_auth(app: State<'_, Arc<Backend>>) -> Result<ProviderAuthSnapshot, String> {
    Ok(app.settings.provider_auth().await)
}
#[tauri::command]
async fn login_provider_oauth(
    app: State<'_, Arc<Backend>>,
    provider: AgentProvider,
) -> Result<ProviderAuthStatus, String> {
    app.login_provider_oauth(provider)
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn logout_provider_oauth(
    app: State<'_, Arc<Backend>>,
    provider: AgentProvider,
) -> Result<ProviderAuthStatus, String> {
    app.logout_provider_oauth(provider)
        .await
        .map_err(|e| e.to_string())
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
type AppState = Arc<Backend>;
#[tauri::command]
async fn preview_agent_harness(
    state: State<'_, AppState>,
    space_dir: Option<String>,
    provider: Option<AgentProvider>,
    profile_id: Option<String>,
    blind_mode: Option<bool>,
    resuming: Option<bool>,
) -> Result<HarnessPreview, String> {
    state
        .preview_agent_harness(space_dir, provider, profile_id, blind_mode, resuming)
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn list_acp_providers(
    app: State<'_, Arc<Backend>>,
) -> Result<Vec<AcpProviderStatus>, String> {
    app.settings
        .list_acp_providers()
        .await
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
        app.update_settings(update).await?;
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
                annotation: None,
                section_id: None,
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
async fn upsert_section(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    id: Option<String>,
    title: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    color: Option<String>,
) -> Result<CanvasSection, String> {
    app.store
        .section(
            &space_dir,
            Move {
                id: id.unwrap_or_default(),
                x,
                y,
                w: Some(w),
                h: Some(h),
            },
            title,
            color,
        )
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn move_sections(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    moves: Vec<Move>,
) -> Result<SpaceBoard, String> {
    app.store
        .edit_sections(&space_dir, moves, vec![])
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn delete_sections(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    ids: Vec<String>,
) -> Result<SpaceBoard, String> {
    app.store
        .edit_sections(&space_dir, vec![], ids)
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn generate_session_title(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    provider: AgentProvider,
    prompt: String,
    response_snippet: Option<String>,
) -> Result<String, String> {
    title::generate(
        app.inner(),
        &space_dir,
        provider,
        &prompt,
        response_snippet.as_deref(),
    )
    .await
    .map_err(|e| e.to_string())
}
#[tauri::command]
async fn get_space_storage_summary(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
) -> Result<SpaceStorageSummary, String> {
    let backend = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || backend.store.storage_summary(&space_dir))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn cleanup_space_caches(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    options: CacheCleanupOptions,
) -> Result<SpaceStorageSummary, String> {
    let backend = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || backend.cleanup_space_caches(&space_dir, options))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn compress_space_assets(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    request: CompressAssetsRequest,
) -> Result<CompressAssetsResult, String> {
    let backend = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || backend.compress_space_assets(&space_dir, request))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn delete_scratch_paths(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    relative_paths: Vec<String>,
) -> Result<SpaceStorageSummary, String> {
    let backend = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        backend
            .store
            .delete_scratch_paths(&space_dir, relative_paths)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}
#[tauri::command]
async fn sync_selection(
    handle: tauri::AppHandle,
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    selection: SelectionSnapshot,
) -> Result<(), String> {
    app.set_selection(&space_dir, selection.clone())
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
async fn list_skills(
    app: State<'_, Arc<Backend>>,
    space_dir: Option<String>,
) -> Result<Vec<SkillEntry>, String> {
    skills::list(&app.settings.dir().join("skills"), space_dir.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn read_skill(
    app: State<'_, Arc<Backend>>,
    space_dir: Option<String>,
    scope: Option<SkillScope>,
    slug: String,
) -> Result<SkillDetail, String> {
    skills::read(
        &app.settings.dir().join("skills"),
        space_dir.as_deref(),
        scope,
        &slug,
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_skill(
    app: State<'_, Arc<Backend>>,
    space_dir: Option<String>,
    scope: SkillScope,
    slug: String,
    content: String,
) -> Result<SkillDetail, String> {
    skills::save(
        &app.settings.dir().join("skills"),
        space_dir.as_deref(),
        scope,
        &slug,
        &content,
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn delete_skill(
    app: State<'_, Arc<Backend>>,
    space_dir: Option<String>,
    scope: SkillScope,
    slug: String,
) -> Result<(), String> {
    skills::delete(
        &app.settings.dir().join("skills"),
        space_dir.as_deref(),
        scope,
        &slug,
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn copy_skill(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    from: SkillScope,
    to: SkillScope,
    slug: String,
    overwrite: bool,
) -> Result<SkillEntry, String> {
    skills::copy_skill(
        &app.settings.dir().join("skills"),
        &space_dir,
        from,
        to,
        &slug,
        overwrite,
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_skill_enabled(space_dir: String, slug: String, enabled: bool) -> Result<(), String> {
    skills::set_enabled(&space_dir, &slug, enabled).map_err(|e| e.to_string())
}

#[tauri::command]
async fn import_skills_local(
    app: State<'_, Arc<Backend>>,
    space_dir: Option<String>,
    scope: SkillScope,
    source_dir: String,
    overwrite: bool,
) -> Result<Vec<SkillEntry>, String> {
    skills::import_local(
        &app.settings.dir().join("skills"),
        space_dir.as_deref(),
        scope,
        std::path::Path::new(&source_dir),
        overwrite,
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn import_skills_github(
    app: State<'_, Arc<Backend>>,
    space_dir: Option<String>,
    scope: SkillScope,
    url: String,
    overwrite: bool,
) -> Result<Vec<SkillEntry>, String> {
    skills::import_github(
        &app.settings.dir().join("skills"),
        space_dir.as_deref(),
        scope,
        &url,
        overwrite,
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_external_skill_sources() -> Result<Vec<ExternalSkillSource>, String> {
    Ok(skills::list_external_sources())
}

#[tauri::command]
async fn open_skills_folder(
    app: State<'_, Arc<Backend>>,
    scope: SkillScope,
    space_dir: Option<String>,
    slug: Option<String>,
) -> Result<String, String> {
    let path = skills::ensure_dir(
        &app.settings.dir().join("skills"),
        scope,
        space_dir.as_deref(),
        slug.as_deref(),
    )
    .map_err(|e| e.to_string())?;
    open_default(&path)?;
    Ok(path)
}

#[tauri::command]
async fn list_space_skills(space_dir: String) -> Result<Vec<SpaceSkillEntry>, String> {
    store::list_space_skills(&space_dir).map_err(|e| e.to_string())
}

#[tauri::command]
async fn open_space_skills_folder(space_dir: String) -> Result<String, String> {
    let path = store::ensure_space_skills_dir(&space_dir).map_err(|e| e.to_string())?;
    open_default(&path)?;
    Ok(path)
}

#[tauri::command]
async fn open_space_folder(app: State<'_, Arc<Backend>>, space_dir: String) -> Result<(), String> {
    let board = app.store.board(&space_dir).map_err(|e| e.to_string())?;
    let canonical = std::fs::canonicalize(&board.space_dir).map_err(|e| e.to_string())?;
    if !canonical.is_dir() {
        return Err("Space directory not found".into());
    }
    let raw = canonical.to_string_lossy();
    let target = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    open_default(target)
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    let url = store::validated_external_url(&url).map_err(|e| e.to_string())?;
    open_default(url.as_str())
}

#[tauri::command]
async fn open_artifact_external(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    artifact_id: String,
) -> Result<(), String> {
    let path = resolve_artifact_asset_path(&app, &space_dir, &artifact_id)?;
    open_default(path.to_str().ok_or("Invalid path")?)
}

fn resolve_artifact_asset_path(
    app: &Backend,
    space_dir: &str,
    artifact_id: &str,
) -> Result<PathBuf, String> {
    // Store rejects linked assets directories and checks canonical containment.
    app.store
        .external_artifact_path(space_dir, artifact_id)
        .map(PathBuf::from)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn update_artifact_label(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    artifact_id: String,
    label: Option<String>,
) -> Result<SpaceBoard, String> {
    app.store
        .update_artifact_label(&space_dir, &artifact_id, label)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn update_artifact_annotation(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    artifact_id: String,
    annotation: Option<String>,
) -> Result<SpaceBoard, String> {
    app.store
        .update_artifact_annotation(&space_dir, &artifact_id, annotation)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn reveal_artifact_in_folder(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    artifact_id: String,
) -> Result<(), String> {
    let path = resolve_artifact_asset_path(&app, &space_dir, &artifact_id)?;
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut cmd = std::process::Command::new("explorer.exe");
        // Explorer expects /select,"path with spaces" as a single switch.
        cmd.raw_arg(format!("/select,\"{}\"", path.display()));
        cmd
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut cmd = std::process::Command::new("open");
        cmd.arg("-R").arg(path);
        cmd
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut cmd = std::process::Command::new("xdg-open");
        cmd.arg(path.parent().ok_or("Missing parent")?);
        cmd
    };
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(windows)]
fn powershell(script: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.creation_flags(0x08000000).args([
        "-NoProfile",
        "-NonInteractive",
        "-STA",
        "-Command",
        script,
    ]);
    cmd
}

#[tauri::command]
async fn copy_artifact_file_to_clipboard(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    artifact_id: String,
) -> Result<(), String> {
    let path = resolve_artifact_asset_path(&app, &space_dir, &artifact_id)?;
    tauri::async_runtime::spawn_blocking(move || copy_file(&path))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(any(windows, target_os = "macos"))]
fn copy_file(path: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    let status = powershell(
        "$ErrorActionPreference='Stop'; Set-Clipboard -LiteralPath $env:SIETCH_CLIP_PATH",
    )
    .env("SIETCH_CLIP_PATH", path)
    .status();
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("osascript")
        .args([
            "-e",
            "on run argv\nset the clipboard to (POSIX file (item 1 of argv))\nend run",
            "--",
        ])
        .arg(path)
        .status();
    if status.map_err(|e| e.to_string())?.success() {
        Ok(())
    } else {
        Err("Clipboard copy failed".into())
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn copy_file(path: &std::path::Path) -> Result<(), String> {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let uri = tauri::Url::from_file_path(path).map_err(|_| "Invalid file URI")?;
    for (exe, args) in [
        ("wl-copy", &["--type", "text/uri-list"][..]),
        (
            "xclip",
            &["-selection", "clipboard", "-t", "text/uri-list"][..],
        ),
    ] {
        if let Ok(mut child) = Command::new(exe).args(args).stdin(Stdio::piped()).spawn() {
            let written = write!(child.stdin.take().unwrap(), "{uri}\r\n");
            if child.wait().is_ok_and(|s| s.success()) && written.is_ok() {
                return Ok(());
            }
        }
    }
    Err("Clipboard copy failed with wl-copy and xclip".into())
}

#[cfg(windows)]
const SIETCH_ICON_PNG: &[u8] = include_bytes!("../icons/icon.png");

#[tauri::command]
fn notify_completion(title: String, body: String) -> Result<(), String> {
    let clean = |s: String, n| {
        s.chars()
            .filter(|c| !c.is_control())
            .take(n)
            .collect::<String>()
    };
    let title = clean(title, 120);
    let body = clean(body, 240);
    if title.trim().is_empty() && body.trim().is_empty() {
        return Ok(());
    }
    #[cfg(windows)]
    let icon = {
        let settings = Settings::home().map_err(|e| e.to_string())?;
        let path = settings.dir().join("sietch-icon.png");
        if std::fs::metadata(&path).map(|m| m.len()).ok() != Some(SIETCH_ICON_PNG.len() as u64) {
            std::fs::create_dir_all(settings.dir()).map_err(|e| e.to_string())?;
            store::atomic(&path, SIETCH_ICON_PNG).map_err(|e| e.to_string())?;
        }
        path
    };
    std::thread::spawn(move || {
        #[cfg(windows)]
        let _=powershell(r#"
$key = 'HKCU:\Software\Classes\AppUserModelId\com.sietch.desktop'
New-Item -Path $key -Force | Out-Null
Set-ItemProperty -Path $key -Name DisplayName -Value 'Sietch'
Set-ItemProperty -Path $key -Name IconUri -Value $env:SIETCH_ICON
Set-ItemProperty -Path $key -Name IconBackgroundColor -Value 'FF18181B'

[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType=WindowsRuntime] > $null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType=WindowsRuntime] > $null
$title = [Security.SecurityElement]::Escape($env:SIETCH_NOTIF_TITLE)
$body = [Security.SecurityElement]::Escape($env:SIETCH_NOTIF_BODY)
$xml = New-Object Windows.Data.Xml.Dom.XmlDocument
$xml.LoadXml("<toast><visual><binding template='ToastGeneric'><text>$title</text><text>$body</text></binding></visual></toast>")
$toast = [Windows.UI.Notifications.ToastNotification]::new($xml)
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('com.sietch.desktop').Show($toast)
"#).env("SIETCH_ICON",icon).env("SIETCH_NOTIF_TITLE",title).env("SIETCH_NOTIF_BODY",body).status();
        #[cfg(target_os="macos")]
        let _=std::process::Command::new("osascript").args(["-e","on run argv\ndisplay notification (item 2 of argv) with title (item 1 of argv)\nend run","--",&title,&body]).status();
        #[cfg(all(unix, not(target_os = "macos")))]
        let _ = std::process::Command::new("notify-send")
            .args(["--", &title, &body])
            .status();
    });
    Ok(())
}

fn open_default(target: &str) -> Result<(), String> {
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut command = if std::path::Path::new(target).is_absolute() {
            std::process::Command::new("explorer.exe")
        } else {
            let mut opener = std::process::Command::new("rundll32.exe");
            opener.arg("url.dll,FileProtocolHandler");
            opener
        };
        command.creation_flags(0x08000000);
        command
    };
    #[cfg(not(windows))]
    let mut command = std::process::Command::new(if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    });
    let mut child = command.arg(target).spawn().map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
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
            .traffic_light_position(tauri::LogicalPosition::new(
                traffic_lights::LEFT,
                traffic_lights::TAO_EXTRA_HEIGHT,
            ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        builder.decorations(false)
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct PanelDockEvent {
    panel_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    instance_id: Option<String>,
    over: bool,
    rel_x: f64,
    rel_y: f64,
}

fn dock_anchor(
    pop: tauri::PhysicalPosition<i32>,
    width: u32,
    titlebar_center: f64,
    main: tauri::PhysicalPosition<i32>,
    size: tauri::PhysicalSize<u32>,
) -> (bool, f64, f64) {
    if size.width == 0 || size.height == 0 {
        return (false, 0., 0.);
    }
    let x = (pop.x as f64 + width as f64 / 2. - main.x as f64) / size.width as f64;
    let y = (pop.y as f64 + titlebar_center - main.y as f64) / size.height as f64;
    (
        (0.0..1.0).contains(&x) && (0.0..1.0).contains(&y),
        x.clamp(0., 1.),
        y.clamp(0., 1.),
    )
}

#[test]
fn dock_anchor_uses_physical_titlebar_center() {
    use tauri::{PhysicalPosition as Pos, PhysicalSize as Size};
    let at = |x, y| {
        dock_anchor(
            Pos::new(x, y),
            100,
            24.,
            Pos::new(-500, 100),
            Size::new(400, 200),
        )
    };
    assert_eq!(at(-350, 126), (true, 0.5, 0.25));
    // A 42-point titlebar on a 2x display has its center 42 physical pixels down.
    assert_eq!(
        dock_anchor(
            Pos::new(0, -42),
            100,
            42.,
            Pos::new(0, 0),
            Size::new(100, 200)
        ),
        (true, 0.5, 0.)
    );
    assert_eq!(at(-550, 76), (true, 0., 0.));
    assert_eq!(at(-551, 300), (false, 0., 1.));
    assert_eq!(at(-150, 76), (false, 1., 0.));
    assert_eq!(
        dock_anchor(Pos::new(0, 0), 100, 24., Pos::new(0, 0), Size::new(0, 200)),
        (false, 0., 0.)
    );
}

fn dock_target(
    app: &tauri::AppHandle,
    panel: &PanelWindowEvent,
    pos: Option<tauri::PhysicalPosition<i32>>,
) -> Option<(tauri::WebviewWindow, tauri::WebviewWindow, PanelDockEvent)> {
    let main = app.get_webview_window("main")?;
    let win = app.get_webview_window(&panel.window_label)?;
    if main.is_minimized().ok()? || !main.is_visible().ok()? {
        return None;
    }
    #[cfg(target_os = "macos")]
    let titlebar_center = traffic_lights::HEIGHT / 2. * win.scale_factor().ok()?;
    #[cfg(not(target_os = "macos"))]
    let titlebar_center = 24.;
    let (over, rel_x, rel_y) = dock_anchor(
        pos.or_else(|| win.outer_position().ok())?,
        win.outer_size().ok()?.width,
        titlebar_center,
        main.outer_position().ok()?,
        main.outer_size().ok()?,
    );
    Some((
        win,
        main,
        PanelDockEvent {
            panel_id: panel.panel_id.clone(),
            instance_id: panel.instance_id.clone(),
            over,
            rel_x,
            rel_y,
        },
    ))
}

#[cfg(windows)]
fn left_pressed() -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(key: i32) -> i16;
    }
    // SAFETY: VK_LBUTTON is a valid virtual key and the call takes no pointers.
    unsafe { GetAsyncKeyState(0x01) < 0 }
}

#[derive(Default)]
struct DockDrag {
    hover: Option<PanelDockEvent>,
    last_move: Option<Instant>,
    last_emit: Option<Instant>,
    polling: bool,
}

impl DockDrag {
    fn leave(&mut self, app: &tauri::AppHandle) {
        if let Some(mut event) = self.hover.take() {
            event.over = false;
            let _ = app.emit("sietch:panel-dock-hover", event);
        }
    }
}

fn poll_dock(app: tauri::AppHandle, panel: PanelWindowEvent, drag: Arc<Mutex<DockDrag>>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(40));
        {
            let mut state = drag.lock().unwrap();
            if state.hover.is_none() {
                state.polling = false;
                return;
            }
            #[cfg(windows)]
            if left_pressed() {
                continue;
            }
            #[cfg(not(windows))]
            if state.last_move.unwrap().elapsed() < Duration::from_millis(280) {
                continue;
            }
        }
        // Serialize the final geometry check with moves and destruction on the UI thread.
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let mut state = drag.lock().unwrap();
            state.polling = false;
            if state.hover.is_none() {
                return;
            }
            #[cfg(windows)]
            let moving = left_pressed();
            #[cfg(not(windows))]
            let moving = state.last_move.unwrap().elapsed() < Duration::from_millis(280);
            if moving {
                state.polling = true;
                drop(state);
                poll_dock(handle, panel, drag);
                return;
            }
            state.leave(&handle);
            drop(state);
            if let Some((win, main, event)) = dock_target(&handle, &panel, None) {
                if event.over && handle.emit("sietch:panel-redock", event).is_ok() {
                    let _ = win.close();
                    let _ = main.set_focus();
                }
            }
        });
        return;
    });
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
        traffic_lights::install(&win);
        let closed = PanelWindowEvent {
            open: false,
            ..event.clone()
        };
        let app = handle.clone();
        let created = Instant::now();
        let drag = Arc::new(Mutex::new(DockDrag::default()));
        win.on_window_event(move |e| match e {
            tauri::WindowEvent::Moved(pos) if created.elapsed() >= Duration::from_millis(450) => {
                let target = dock_target(&app, &closed, Some(*pos));
                let mut state = drag.lock().unwrap();
                let Some((_, _, hover)) = target.filter(|(_, _, event)| event.over) else {
                    state.leave(&app);
                    return;
                };
                #[cfg(windows)]
                if state.hover.is_none() && !left_pressed() {
                    return;
                }
                let now = Instant::now();
                state.last_move = Some(now);
                if state.hover.is_none()
                    || state
                        .last_emit
                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(33))
                {
                    let _ = app.emit("sietch:panel-dock-hover", &hover);
                    state.last_emit = Some(now);
                }
                state.hover = Some(hover);
                if !state.polling {
                    state.polling = true;
                    poll_dock(app.clone(), closed.clone(), drag.clone());
                }
            }
            tauri::WindowEvent::Destroyed => {
                drag.lock().unwrap().leave(&app);
                let _ = app.emit("sietch:panel-window", &closed);
            }
            _ => {}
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
                ref_files: None,
                section_id: None,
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
async fn save_pasted_image(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    filename: Option<String>,
    mime_type: String,
    bytes_base64: String,
) -> Result<WorkspaceFileEntry, String> {
    app.store
        .save_pasted_image_base64(&space_dir, filename.as_deref(), &mime_type, &bytes_base64)
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn steer_agent(
    app: State<'_, Arc<Backend>>,
    run_id: String,
    prompt: String,
    extra_images: Option<Vec<String>>,
) -> Result<SteerResult, String> {
    app.steer_agent(&run_id, prompt, extra_images.unwrap_or_default())
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn compact_agent_thread(
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    thread_id: String,
    options: AgentRunOptions,
) -> Result<serde_json::Value, String> {
    app.compact_agent_thread(space_dir, thread_id, options)
        .await
        .map_err(|e| e.to_string())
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
    acp_provider_id: Option<String>,
    fast_mode: Option<bool>,
    blind_mode: Option<bool>,
    creator_mode: Option<bool>,
    access_mode: Option<AgentAccessMode>,
    handoff_context: Option<String>,
    extra_images: Option<Vec<String>>,
    references: Option<Vec<RunReference>>,
    account_id: Option<String>,
    profile_id: Option<String>,
    auto_failover: Option<bool>,
) -> Result<serde_json::Value, String> {
    let options = AgentRunOptions {
        acp_provider_id,
        blind_mode: blind_mode.unwrap_or_default(),
        creator_mode: creator_mode.unwrap_or_default(),
        extra_images: extra_images.unwrap_or_default(),
        account_id,
        profile_id,
        auto_failover,
        references: references.unwrap_or_default(),
        handoff_context,
        provider,
        model,
        reasoning_effort,
        access_mode,
        fast_mode,
        ..Default::default()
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
fn get_plugin_widget_url(
    app: State<'_, Arc<Backend>>,
    plugin_id: String,
    widget_id: String,
    popover: Option<bool>,
) -> Result<String, String> {
    app.widget_url(&plugin_id, &widget_id, popover.unwrap_or_default())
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
async fn list_marketplace_plugins(
    app: State<'_, Arc<Backend>>,
    registry_url: Option<String>,
    refresh: Option<bool>,
) -> Result<marketplace::MarketplaceCatalog, String> {
    marketplace::list_catalog(
        app.settings.dir(),
        &app.plugins,
        registry_url.as_deref(),
        refresh.unwrap_or(false),
    )
    .await
    .map_err(|e| e.to_string())
}
#[tauri::command]
async fn install_marketplace_plugin(
    app: State<'_, Arc<Backend>>,
    handle: tauri::AppHandle,
    item_id: String,
    registry_url: Option<String>,
) -> Result<PluginInfo, String> {
    marketplace::install_from_marketplace(
        app.settings.dir(),
        &app.plugins,
        &item_id,
        registry_url.as_deref(),
        |event| {
            let _ = handle.emit("sietch:marketplace-progress", event);
        },
    )
    .await
    .map_err(|e| e.to_string())
}
#[tauri::command]
async fn uninstall_marketplace_plugin(
    app: State<'_, Arc<Backend>>,
    plugin_id: String,
) -> Result<(), String> {
    marketplace::uninstall_managed(app.settings.dir(), &app.plugins, &plugin_id)
        .await
        .map_err(|e| e.to_string())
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
async fn diagnose_plugin(app: State<'_, Arc<Backend>>, id: String) -> Result<PluginInfo, String> {
    app.plugins.diagnose(&id).await.map_err(|e| e.to_string())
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
        .on_window_event(|window, event| {
            if matches!(
                event,
                tauri::WindowEvent::Resized(_)
                    | tauri::WindowEvent::ScaleFactorChanged { .. }
                    | tauri::WindowEvent::ThemeChanged(_)
            ) {
                traffic_lights::apply(window);
            }
        })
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
            let panels = docs.clone();
            let _ = backend.panels.open_request.set(Arc::new(move |event| {
                let _ = panels.emit("sietch:open-panel-request", event);
            }));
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
            app.manage(Arc::new(TerminalManager::default()));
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
                traffic_lights::install(&main);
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
            get_plugin_card_renderer_session,
            get_plugin_panel_session,
            get_panel_storage,
            set_panel_storage,
            list_plugin_docs,
            read_plugin_doc,
            write_plugin_doc,
            watch_space_docs,
            report_panel_diagnostics,
            get_plugin_panel_url,
            get_plugin_widget_url,
            list_plugins,
            install_plugin,
            list_marketplace_plugins,
            install_marketplace_plugin,
            uninstall_marketplace_plugin,
            remove_plugin,
            set_plugin_enabled,
            reload_plugin,
            diagnose_plugin,
            update_plugin_config,
            get_plugin_logs,
            run_plugin_action,
            cancel_plugin_job,
            add_provider_account,
            update_provider_account,
            remove_provider_account,
            upsert_agent_profile,
            delete_agent_profile,
            login_account_oauth,
            logout_account_oauth,
            get_accounts_auth,
            get_accounts_usage,
            get_provider_auth,
            login_provider_oauth,
            logout_provider_oauth,
            get_provider_usage,
            repair_thumbnail,
            preview_agent_harness,
            list_acp_providers,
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
            cleanup_space_caches,
            compress_space_assets,
            delete_scratch_paths,
            get_space_storage_summary,
            generate_session_title,
            delete_sections,
            move_sections,
            upsert_section,
            sync_selection,
            get_selection,
            list_run_logs,
            get_run_log,
            get_sessions,
            save_sessions,
            get_workspaces,
            save_workspaces,
            list_skills,
            read_skill,
            save_skill,
            delete_skill,
            copy_skill,
            set_skill_enabled,
            import_skills_local,
            import_skills_github,
            list_external_skill_sources,
            open_skills_folder,
            list_space_skills,
            open_space_skills_folder,
            open_space_folder,
            open_external_url,
            open_artifact_external,
            update_artifact_label,
            update_artifact_annotation,
            spawn_terminal,
            write_terminal,
            resize_terminal,
            close_terminal,
            reveal_artifact_in_folder,
            copy_artifact_file_to_clipboard,
            notify_completion,
            list_workspace_files,
            open_panel_window,
            close_panel_window,
            broadcast_active_space,
            broadcast_focus_artifact,
            generate_image,
            compact_agent_thread,
            run_agent,
            steer_agent,
            save_pasted_image,
            cancel_agent
        ])
        .build(tauri::generate_context!())
        .expect("Sietch startup failed")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                app.state::<Arc<TerminalManager>>().close_all();
                let backend = app.state::<Arc<Backend>>();
                tauri::async_runtime::block_on(backend.shutdown());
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
