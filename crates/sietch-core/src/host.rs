use crate::{
    bridge::Backend,
    settings::Settings,
    store::{list_spaces as scan, Store},
    terminal::TerminalManager,
    *,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};
use tokio::sync::{broadcast, Mutex};

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "event", content = "payload")]
pub enum HostEvent {
    #[serde(rename = "sietch:daemon-resync")]
    DaemonResync(()),
    #[serde(rename = "sietch:board-changed")]
    BoardChanged(SpaceBoard),
    #[serde(rename = "sietch:selection-changed")]
    SelectionChanged(SelectionChangedEvent),
    #[serde(rename = "sietch:agent-event")]
    AgentEvent(AgentEvent),
    #[serde(rename = "sietch:plugins-changed")]
    PluginsChanged(Vec<PluginInfo>),
    #[serde(rename = "sietch:plugin-progress")]
    PluginProgress(PluginProgressEvent),
    #[serde(rename = "sietch:plugin-doc-changed")]
    PluginDocChanged(PluginDocChangedEvent),
    #[serde(rename = "sietch:gpu-busy")]
    GpuBusy(GpuBusyEvent),
    #[serde(rename = "sietch:panel-snapshot-request")]
    PanelSnapshotRequest(PanelSnapshotRequestEvent),
    #[serde(rename = "sietch:open-panel-request")]
    OpenPanelRequest(PanelOpenRequestEvent),
    #[serde(rename = "sietch:terminal-data")]
    TerminalData(TerminalDataEvent),
    #[serde(rename = "sietch:terminal-exit")]
    TerminalExit(TerminalExitEvent),
    #[serde(rename = "sietch:marketplace-progress")]
    MarketplaceProgress(marketplace::MarketplaceProgressEvent),
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DaemonInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_id: Option<String>,
    pub server_id: String,
    pub pid: u32,
    pub url: String,
    pub bridge_url: String,
    pub version: String,
    pub platform: String,
    pub hostname: String,
    pub started_at: String,
}
fn identity(settings: &Settings) -> anyhow::Result<String> {
    let dir = settings.dir();
    std::fs::create_dir_all(dir)?;
    let path = dir.join("daemon-identity.json");
    if !path.try_exists()? {
        let file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(
            &file,
            &json!({"serverId":uuid::Uuid::new_v4().to_string(),"createdAt":chrono::Utc::now().to_rfc3339()}),
        )?;
        if let Err(e) = file.persist_noclobber(&path) {
            if e.error.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(e.error.into());
            }
        }
    }
    let data: Value = serde_json::from_reader(std::fs::File::open(path)?)?;
    Ok(uuid::Uuid::parse_str(data["serverId"].as_str().unwrap_or_default())?.to_string())
}
pub trait RemoteControl: Send + Sync {
    fn control(&self, method: &str, params: Value) -> Result<Value, String>;
}
pub struct HostRuntime {
    pub remote: Option<Arc<dyn RemoteControl>>,
    pub backend: Arc<Backend>,
    terminals: Arc<TerminalManager>,
    events: broadcast::Sender<HostEvent>,
    plugins_startup: Arc<Mutex<()>>,
    pub info: DaemonInfo,
}
impl HostRuntime {
    pub async fn start(settings: Settings, url: String) -> anyhow::Result<Self> {
        let server_id = identity(&settings)?;
        let (events, _) = broadcast::channel(4096);
        macro_rules! callback {
            ($variant:ident) => {{
                let tx = events.clone();
                Arc::new(move |event| {
                    let _ = tx.send(HostEvent::$variant(event));
                })
            }};
        }
        let backend = Backend::start_with_callbacks(
            Store::new(callback!(BoardChanged)),
            settings,
            callback!(AgentEvent),
            callback!(PluginsChanged),
            callback!(PluginProgress),
        )
        .await?;
        let _ = backend.panels.open_request.set(callback!(OpenPanelRequest));
        let _ = backend.panels.changed.set(callback!(PluginDocChanged));
        let _ = backend.panels.request.set(callback!(PanelSnapshotRequest));
        *backend.plugins.gpu.lock().unwrap() = Some(callback!(GpuBusy));
        let plugins = backend.plugins.clone();
        let plugins_startup = Arc::new(Mutex::new(()));
        let starting = plugins_startup.clone().try_lock_owned().unwrap();
        tokio::spawn(async move {
            plugins.start_all().await;
            drop(starting);
        });
        let info = DaemonInfo {
            build_id: None,
            server_id,
            pid: std::process::id(),
            url,
            bridge_url: backend.url.clone(),
            version: env!("CARGO_PKG_VERSION").into(),
            platform: std::env::consts::OS.into(),
            hostname: hostname::get()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            started_at: chrono::Utc::now().to_rfc3339(),
        };
        Ok(Self {
            remote: None,
            backend,
            info,
            events,
            plugins_startup,
            terminals: Arc::default(),
        })
    }
    pub fn subscribe(&self) -> broadcast::Receiver<HostEvent> {
        self.events.subscribe()
    }
    pub async fn shutdown(&self) {
        self.terminals.close_all();
        self.backend.shutdown().await;
        let _ready = self.plugins_startup.lock().await;
        self.backend.plugins.stop_all().await;
    }
    pub async fn dispatch(&self, method: &str, params: Value) -> Result<Value, String> {
        // Decode the same camelCase object for Tauri and HTTP. Box only the selected
        // operation so the dispatcher future stays small on Windows worker stacks.
        macro_rules! call {
            ($name:ident $(, $field:ident: $ty:ty)*) => {{
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct Params { $($field: $ty,)* }
                let Params { $($field,)* } = serde_json::from_value(params)
                    .map_err(|e| format!("{method}: {e}"))?;
                let result = Box::pin(self.$name($($field),*)).await?;
                serde_json::to_value(result).map_err(|e| e.to_string())
            }}
        }
        match method {
            "list_active_runs" => call!(list_active_runs, space_dir: Option<String>),
            "get_remote_daemon_status"
            | "set_remote_access"
            | "create_pairing_offer"
            | "revoke_paired_client" => self
                .remote
                .as_ref()
                .ok_or("Remote control unavailable in embedded mode")?
                .control(method, params),
            "get_host_info" => Ok(json!(self.info)),
            "spawn_terminal" => {
                call!(spawn_terminal, id: Option<String>, cwd: String, cols: u16, rows: u16, shell: Option<String>)
            }
            "write_terminal" => call!(write_terminal, id: String, data: String),
            "resize_terminal" => call!(resize_terminal, id: String, cols: u16, rows: u16),
            "close_terminal" => call!(close_terminal, id: String),
            "list_acp_providers" => call!(list_acp_providers),
            "get_plugin_card_renderer_session" => {
                call!(get_plugin_card_renderer_session, plugin_id: String, renderer_id: String)
            }
            "get_plugin_panel_session" => {
                call!(get_plugin_panel_session, plugin_id: String, panel_id: String)
            }
            "get_panel_storage" => {
                call!(get_panel_storage, space_dir: String, plugin_id: String, scope: Option<String>)
            }
            "set_panel_storage" => {
                call!(set_panel_storage, space_dir: String, plugin_id: String, key: String, value: serde_json::Value, scope: Option<String>)
            }
            "list_plugin_docs" => call!(list_plugin_docs, space_dir: String, plugin_id: String),
            "read_plugin_doc" => {
                call!(read_plugin_doc, space_dir: String, plugin_id: String, path: String)
            }
            "write_plugin_doc" => {
                call!(write_plugin_doc, space_dir: String, plugin_id: String, path: String, content: String, expected_revision: Option<String>)
            }
            "watch_space_docs" => call!(watch_space_docs, space_dir: String),
            "report_panel_diagnostics" => {
                call!(report_panel_diagnostics, space_dir: String, plugin_id: String, panel_id: String, doc_path: Option<String>, ok: bool, errors: Vec<String>, fps: Option<f64>, uniforms: Option<serde_json::Value>)
            }
            "add_provider_account" => {
                call!(add_provider_account, provider: AgentProvider, label: String)
            }
            "update_provider_account" => {
                call!(update_provider_account, id: String, label: Option<String>, enabled: Option<bool>, is_default: Option<bool>)
            }
            "remove_provider_account" => call!(remove_provider_account, id: String),
            "upsert_agent_profile" => call!(upsert_agent_profile, profile: AgentProfile),
            "delete_agent_profile" => call!(delete_agent_profile, id: String),
            "login_account_oauth" => call!(login_account_oauth, account_id: String),
            "logout_account_oauth" => call!(logout_account_oauth, account_id: String),
            "get_accounts_auth" => call!(get_accounts_auth),
            "get_accounts_usage" => call!(get_accounts_usage),
            "get_provider_auth" => call!(get_provider_auth),
            "login_provider_oauth" => call!(login_provider_oauth, provider: AgentProvider),
            "logout_provider_oauth" => call!(logout_provider_oauth, provider: AgentProvider),
            "get_provider_usage" => call!(get_provider_usage),
            "repair_thumbnail" => call!(repair_thumbnail, space_dir: String, artifact_id: String),
            "preview_agent_harness" => {
                call!(preview_agent_harness, space_dir: Option<String>, provider: Option<AgentProvider>, profile_id: Option<String>, blind_mode: Option<bool>, resuming: Option<bool>)
            }
            "get_settings" => call!(get_settings),
            "update_settings" => call!(update_settings, update: SettingsUpdate),
            "list_spaces" => call!(list_spaces),
            "create_space" => call!(create_space, title: String, custom_dir: Option<String>),
            "open_space" => call!(open_space, space_dir: String),
            "rename_space" => call!(rename_space, space_dir: String, title: String),
            "set_space_local_only" => {
                call!(set_space_local_only, space_dir: String, local_only: bool)
            }
            "get_board" => call!(get_board, space_dir: String),
            "import_files" => {
                call!(import_files, space_dir: String, paths: Vec<String>, x: Option<f64>, y: Option<f64>)
            }
            "import_bytes" => {
                call!(import_bytes, space_dir: String, filename: String, mime_type: String, bytes_base64: String, x: Option<f64>, y: Option<f64>, media_kind: Option<MediaKind>, parent_ids: Option<Vec<String>>, mask_for_id: Option<String>, label: Option<String>)
            }
            "move_artifacts" => call!(move_artifacts, space_dir: String, moves: Vec<Move>),
            "delete_artifacts" => call!(delete_artifacts, space_dir: String, ids: Vec<String>),
            "move_notes" => call!(move_notes, space_dir: String, moves: Vec<Move>),
            "delete_notes" => call!(delete_notes, space_dir: String, ids: Vec<String>),
            "upsert_note" => {
                call!(upsert_note, space_dir: String, id: Option<String>, text: String, x: f64, y: f64, w: Option<f64>, h: Option<f64>)
            }
            "upsert_section" => {
                call!(upsert_section, space_dir: String, id: Option<String>, title: String, x: f64, y: f64, w: f64, h: f64, color: Option<String>)
            }
            "move_sections" => call!(move_sections, space_dir: String, moves: Vec<Move>),
            "delete_sections" => call!(delete_sections, space_dir: String, ids: Vec<String>),
            "generate_session_title" => {
                call!(generate_session_title, space_dir: String, provider: AgentProvider, prompt: String, response_snippet: Option<String>)
            }
            "get_space_storage_summary" => call!(get_space_storage_summary, space_dir: String),
            "cleanup_space_caches" => {
                call!(cleanup_space_caches, space_dir: String, options: CacheCleanupOptions)
            }
            "compress_space_assets" => {
                call!(compress_space_assets, space_dir: String, request: CompressAssetsRequest)
            }
            "delete_scratch_paths" => {
                call!(delete_scratch_paths, space_dir: String, relative_paths: Vec<String>)
            }
            "sync_selection" => {
                call!(sync_selection, space_dir: String, selection: SelectionSnapshot)
            }
            "get_selection" => call!(get_selection, space_dir: String),
            "list_run_logs" => call!(list_run_logs, space_dir: String),
            "get_run_log" => call!(get_run_log, space_dir: String, run_id: String),
            "get_sessions" => call!(get_sessions, space_dir: String),
            "save_sessions" => call!(save_sessions, space_dir: String, data: serde_json::Value),
            "list_workspace_files" => call!(list_workspace_files, space_dir: String),
            "get_workspaces" => call!(get_workspaces, space_dir: String),
            "save_workspaces" => call!(save_workspaces, space_dir: String, data: serde_json::Value),
            "list_skills" => call!(list_skills, space_dir: Option<String>),
            "read_skill" => {
                call!(read_skill, space_dir: Option<String>, scope: Option<SkillScope>, slug: String)
            }
            "save_skill" => {
                call!(save_skill, space_dir: Option<String>, scope: SkillScope, slug: String, content: String)
            }
            "delete_skill" => {
                call!(delete_skill, space_dir: Option<String>, scope: SkillScope, slug: String)
            }
            "copy_skill" => {
                call!(copy_skill, space_dir: String, from: SkillScope, to: SkillScope, slug: String, overwrite: bool)
            }
            "set_skill_enabled" => {
                call!(set_skill_enabled, space_dir: String, slug: String, enabled: bool)
            }
            "import_skills_local" => {
                call!(import_skills_local, space_dir: Option<String>, scope: SkillScope, source_dir: String, overwrite: bool)
            }
            "import_skills_github" => {
                call!(import_skills_github, space_dir: Option<String>, scope: SkillScope, url: String, overwrite: bool)
            }
            "list_external_skill_sources" => call!(list_external_skill_sources),
            "list_space_skills" => call!(list_space_skills, space_dir: String),
            "update_artifact_label" => {
                call!(update_artifact_label, space_dir: String, artifact_id: String, label: Option<String>)
            }
            "update_artifact_annotation" => {
                call!(update_artifact_annotation, space_dir: String, artifact_id: String, annotation: Option<String>)
            }
            "generate_image" => {
                call!(generate_image, space_dir: String, model_id: String, prompt: String, aspect_ratio: Option<String>, image_size: Option<String>, parent_ids: Option<Vec<String>>, target_x: Option<f64>, target_y: Option<f64>, params: Option<serde_json::Value>, job_id: Option<String>)
            }
            "save_pasted_image" => {
                call!(save_pasted_image, space_dir: String, filename: Option<String>, mime_type: String, bytes_base64: String)
            }
            "steer_agent" => {
                call!(steer_agent, run_id: String, prompt: String, extra_images: Option<Vec<String>>)
            }
            "compact_agent_thread" => {
                call!(compact_agent_thread, space_dir: String, thread_id: String, options: AgentRunOptions)
            }
            "run_agent" => {
                call!(run_agent, space_dir: String, prompt: String, thread_id: Option<String>, selection: SelectionSnapshot, model: Option<String>, reasoning_effort: Option<String>, provider: Option<AgentProvider>, acp_provider_id: Option<String>, fast_mode: Option<bool>, blind_mode: Option<bool>, creator_mode: Option<bool>, access_mode: Option<AgentAccessMode>, handoff_context: Option<String>, extra_images: Option<Vec<String>>, references: Option<Vec<RunReference>>, account_id: Option<String>, profile_id: Option<String>, auto_failover: Option<bool>)
            }
            "cancel_agent" => call!(cancel_agent, run_id: String),
            "get_plugin_widget_url" => {
                call!(get_plugin_widget_url, plugin_id: String, widget_id: String, popover: Option<bool>)
            }
            "get_plugin_panel_url" => {
                call!(get_plugin_panel_url, plugin_id: String, panel_id: String)
            }
            "list_plugins" => call!(list_plugins),
            "list_marketplace_plugins" => {
                call!(list_marketplace_plugins, registry_url: Option<String>, refresh: Option<bool>)
            }
            "install_marketplace_plugin" => {
                call!(install_marketplace_plugin, item_id: String, registry_url: Option<String>)
            }
            "uninstall_marketplace_plugin" => {
                call!(uninstall_marketplace_plugin, plugin_id: String)
            }
            "install_plugin" => call!(install_plugin, path: PathBuf),
            "remove_plugin" => call!(remove_plugin, plugin_id: String),
            "set_plugin_enabled" => call!(set_plugin_enabled, plugin_id: String, enabled: bool),
            "reload_plugin" => call!(reload_plugin, plugin_id: String),
            "diagnose_plugin" => call!(diagnose_plugin, id: String),
            "update_plugin_config" => {
                call!(update_plugin_config, plugin_id: String, config: serde_json::Value)
            }
            "get_plugin_logs" => call!(get_plugin_logs, plugin_id: String),
            "run_plugin_action" => {
                call!(run_plugin_action, plugin_id: String, action: String, params: Option<serde_json::Value>, space_dir: Option<String>)
            }
            "cancel_plugin_job" => call!(cancel_plugin_job, plugin_id: String, job_id: String),
            _ => Err(format!("Unknown host method: {method}")),
        }
    }
    // Omitting spaceDir checks the entire host before a local upgrade.
    async fn list_active_runs(&self, space_dir: Option<String>) -> Result<Vec<String>, String> {
        Ok(self
            .backend
            .runs
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, run)| {
                space_dir
                    .as_ref()
                    .is_none_or(|dir| dir == &run.log.space_dir)
            })
            .map(|(id, _)| id.clone())
            .collect())
    }

    async fn spawn_terminal(
        &self,
        id: Option<String>,
        cwd: String,
        cols: u16,
        rows: u16,
        shell: Option<String>,
    ) -> Result<TerminalInfo, String> {
        let app = self.events.clone();
        let terminals = &self.terminals;

        let output = app.clone();
        terminals
            .spawn(
                id,
                &cwd,
                cols,
                rows,
                shell.as_deref(),
                Arc::new(move |event| {
                    let _ = output.send(HostEvent::TerminalData(event));
                }),
                Arc::new(move |event| {
                    let _ = app.send(HostEvent::TerminalExit(event));
                }),
            )
            .map_err(|e| e.to_string())
    }

    async fn write_terminal(&self, id: String, data: String) -> Result<(), String> {
        let terminals = &self.terminals;

        terminals.write(&id, &data).map_err(|e| e.to_string())
    }

    async fn resize_terminal(&self, id: String, cols: u16, rows: u16) -> Result<(), String> {
        let terminals = &self.terminals;

        terminals.resize(&id, cols, rows).map_err(|e| e.to_string())
    }

    async fn close_terminal(&self, id: String) -> Result<(), String> {
        let terminals = &self.terminals;

        terminals.close(&id);
        Ok(())
    }

    async fn list_acp_providers(&self) -> Result<Vec<AcpProviderStatus>, String> {
        self.backend
            .settings
            .list_acp_providers()
            .await
            .map_err(|e| e.to_string())
    }

    async fn get_plugin_card_renderer_session(
        &self,
        plugin_id: String,
        renderer_id: String,
    ) -> Result<PluginCardRendererSessionInfo, String> {
        self.backend.card_renderer_session(&plugin_id, &renderer_id)
    }

    async fn get_plugin_panel_session(
        &self,
        plugin_id: String,
        panel_id: String,
    ) -> Result<PluginPanelSessionInfo, String> {
        let app = &self.backend;
        app.panel_session(&plugin_id, &panel_id)
            .map_err(|e| e.to_string())
    }

    async fn get_panel_storage(
        &self,
        space_dir: String,
        plugin_id: String,
        scope: Option<String>,
    ) -> Result<std::collections::HashMap<String, serde_json::Value>, String> {
        let app = &self.backend;
        app.panel_storage(&space_dir, &plugin_id, scope.as_deref(), None)
            .map_err(|e| e.to_string())
    }

    async fn set_panel_storage(
        &self,
        space_dir: String,
        plugin_id: String,
        key: String,
        value: serde_json::Value,
        scope: Option<String>,
    ) -> Result<(), String> {
        let app = &self.backend;
        app.panel_storage(&space_dir, &plugin_id, scope.as_deref(), Some((key, value)))
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn list_plugin_docs(
        &self,
        space_dir: String,
        plugin_id: String,
    ) -> Result<Vec<String>, String> {
        let app = &self.backend;
        app.list_plugin_docs(&space_dir, &plugin_id)
            .map_err(|e| e.to_string())
    }

    async fn read_plugin_doc(
        &self,
        space_dir: String,
        plugin_id: String,
        path: String,
    ) -> Result<Option<PluginDocSnapshot>, String> {
        let app = &self.backend;
        app.read_plugin_doc(&space_dir, &plugin_id, &path)
            .map_err(|e| e.to_string())
    }

    async fn write_plugin_doc(
        &self,
        space_dir: String,
        plugin_id: String,
        path: String,
        content: String,
        expected_revision: Option<String>,
    ) -> Result<PluginDocSnapshot, String> {
        let app = &self.backend;
        app.write_plugin_doc(
            &space_dir,
            &plugin_id,
            &path,
            &content,
            expected_revision.as_deref(),
        )
        .map_err(|e| e.to_string())
    }

    async fn watch_space_docs(&self, space_dir: String) -> Result<(), String> {
        let app = &self.backend;
        app.watch_space_docs(&space_dir).map_err(|e| e.to_string())
    }

    async fn report_panel_diagnostics(
        &self,
        space_dir: String,
        plugin_id: String,
        panel_id: String,
        doc_path: Option<String>,
        ok: bool,
        errors: Vec<String>,
        fps: Option<f64>,
        uniforms: Option<serde_json::Value>,
    ) -> Result<(), String> {
        let app = &self.backend;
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

    async fn add_provider_account(
        &self,
        provider: AgentProvider,
        label: String,
    ) -> Result<AppSettings, String> {
        let app = &self.backend;
        app.settings
            .add_account(provider, label)
            .map_err(|e| e.to_string())?;
        self.get_settings().await
    }

    async fn update_provider_account(
        &self,
        id: String,
        label: Option<String>,
        enabled: Option<bool>,
        is_default: Option<bool>,
    ) -> Result<AppSettings, String> {
        let app = &self.backend;
        app.update_account(&id, label, enabled, is_default)
            .await
            .map_err(|e| e.to_string())?;
        self.get_settings().await
    }

    async fn remove_provider_account(&self, id: String) -> Result<AppSettings, String> {
        let app = &self.backend;
        app.remove_account(&id).await.map_err(|e| e.to_string())?;
        self.get_settings().await
    }

    async fn upsert_agent_profile(&self, profile: AgentProfile) -> Result<AppSettings, String> {
        let app = &self.backend;
        app.settings
            .upsert_profile(profile)
            .map_err(|e| e.to_string())?;
        self.get_settings().await
    }

    async fn delete_agent_profile(&self, id: String) -> Result<AppSettings, String> {
        let app = &self.backend;
        app.settings
            .delete_profile(&id)
            .map_err(|e| e.to_string())?;
        self.get_settings().await
    }

    async fn login_account_oauth(
        &self,
        account_id: String,
    ) -> Result<ProviderAccountAuthStatus, String> {
        let app = &self.backend;
        app.login_account_oauth(&account_id)
            .await
            .map_err(|e| e.to_string())
    }

    async fn logout_account_oauth(
        &self,
        account_id: String,
    ) -> Result<ProviderAccountAuthStatus, String> {
        let app = &self.backend;
        app.logout_account_oauth(&account_id)
            .await
            .map_err(|e| e.to_string())
    }

    async fn get_accounts_auth(&self) -> Result<Vec<ProviderAccountAuthStatus>, String> {
        let app = &self.backend;
        Ok(app.settings.get_accounts_auth().await)
    }

    async fn get_accounts_usage(&self) -> Result<Vec<ProviderAccountUsage>, String> {
        let app = &self.backend;
        let backend = app.clone();
        tokio::task::spawn_blocking(move || backend.settings.get_accounts_usage())
            .await
            .map_err(|e| e.to_string())
    }

    async fn get_provider_auth(&self) -> Result<ProviderAuthSnapshot, String> {
        let app = &self.backend;
        Ok(app.settings.provider_auth().await)
    }

    async fn login_provider_oauth(
        &self,
        provider: AgentProvider,
    ) -> Result<ProviderAuthStatus, String> {
        let app = &self.backend;
        app.login_provider_oauth(provider)
            .await
            .map_err(|e| e.to_string())
    }

    async fn logout_provider_oauth(
        &self,
        provider: AgentProvider,
    ) -> Result<ProviderAuthStatus, String> {
        let app = &self.backend;
        app.logout_provider_oauth(provider)
            .await
            .map_err(|e| e.to_string())
    }

    async fn get_provider_usage(&self) -> Result<UsageSnapshot, String> {
        let app = &self.backend;
        let backend = app.clone();
        tokio::task::spawn_blocking(move || backend.settings.usage())
            .await
            .map_err(|e| e.to_string())
    }

    async fn repair_thumbnail(
        &self,
        space_dir: String,
        artifact_id: String,
    ) -> Result<Option<String>, String> {
        let app = &self.backend;
        let backend = app.clone();
        tokio::task::spawn_blocking(move || {
            backend.store.repair_thumbnail(&space_dir, &artifact_id)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
    }

    async fn preview_agent_harness(
        &self,
        space_dir: Option<String>,
        provider: Option<AgentProvider>,
        profile_id: Option<String>,
        blind_mode: Option<bool>,
        resuming: Option<bool>,
    ) -> Result<HarnessPreview, String> {
        let state = &self.backend;

        state
            .preview_agent_harness(space_dir, provider, profile_id, blind_mode, resuming)
            .map_err(|e| e.to_string())
    }

    async fn get_settings(&self) -> Result<AppSettings, String> {
        let app = &self.backend;
        async { app.settings.get().await }
            .await
            .map_err(|e: anyhow::Error| e.to_string())
    }

    async fn update_settings(&self, update: SettingsUpdate) -> Result<AppSettings, String> {
        let app = &self.backend;
        async {
            app.update_settings(update).await?;
            app.settings.get().await
        }
        .await
        .map_err(|e: anyhow::Error| e.to_string())
    }

    async fn list_spaces(&self) -> Result<Vec<SpaceSummary>, String> {
        let app = &self.backend;
        async {
            let c = app.settings.config()?;
            scan(c.spaces_root.as_ref(), c.recent)
        }
        .await
        .map_err(|e: anyhow::Error| e.to_string())
    }

    async fn create_space(
        &self,
        title: String,
        custom_dir: Option<String>,
    ) -> Result<SpaceBoard, String> {
        let app = &self.backend;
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

    async fn open_space(&self, space_dir: String) -> Result<SpaceBoard, String> {
        let app = &self.backend;
        async {
            let b = app.store.open(space_dir.as_ref(), None)?;
            app.settings.remember(&b.space_dir)?;
            Ok(b)
        }
        .await
        .map_err(|e: anyhow::Error| e.to_string())
    }

    async fn rename_space(&self, space_dir: String, title: String) -> Result<SpaceBoard, String> {
        let app = &self.backend;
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

    async fn set_space_local_only(
        &self,
        space_dir: String,
        local_only: bool,
    ) -> Result<SpaceBoard, String> {
        let app = &self.backend;
        app.store
            .set_local_only(&space_dir, local_only)
            .map_err(|e| e.to_string())
    }

    async fn get_board(&self, space_dir: String) -> Result<SpaceBoard, String> {
        let app = &self.backend;
        async { app.store.board(&space_dir) }
            .await
            .map_err(|e: anyhow::Error| e.to_string())
    }

    async fn import_files(
        &self,
        space_dir: String,
        paths: Vec<String>,
        x: Option<f64>,
        y: Option<f64>,
    ) -> Result<Vec<CanvasArtifact>, String> {
        let app = &self.backend;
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

    async fn import_bytes(
        &self,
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
        let app = &self.backend;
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

    async fn move_artifacts(
        &self,
        space_dir: String,
        moves: Vec<Move>,
    ) -> Result<SpaceBoard, String> {
        let app = &self.backend;
        async { app.store.edit(&space_dir, false, moves, vec![]) }
            .await
            .map_err(|e: anyhow::Error| e.to_string())
    }

    async fn delete_artifacts(
        &self,
        space_dir: String,
        ids: Vec<String>,
    ) -> Result<SpaceBoard, String> {
        let app = &self.backend;
        async { app.store.edit(&space_dir, false, vec![], ids) }
            .await
            .map_err(|e: anyhow::Error| e.to_string())
    }

    async fn move_notes(&self, space_dir: String, moves: Vec<Move>) -> Result<SpaceBoard, String> {
        let app = &self.backend;
        async { app.store.edit(&space_dir, true, moves, vec![]) }
            .await
            .map_err(|e: anyhow::Error| e.to_string())
    }

    async fn delete_notes(
        &self,
        space_dir: String,
        ids: Vec<String>,
    ) -> Result<SpaceBoard, String> {
        let app = &self.backend;
        async { app.store.edit(&space_dir, true, vec![], ids) }
            .await
            .map_err(|e: anyhow::Error| e.to_string())
    }

    async fn upsert_note(
        &self,
        space_dir: String,
        id: Option<String>,
        text: String,
        x: f64,
        y: f64,
        w: Option<f64>,
        h: Option<f64>,
    ) -> Result<CanvasNote, String> {
        let app = &self.backend;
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

    async fn upsert_section(
        &self,
        space_dir: String,
        id: Option<String>,
        title: String,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        color: Option<String>,
    ) -> Result<CanvasSection, String> {
        let app = &self.backend;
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

    async fn move_sections(
        &self,
        space_dir: String,
        moves: Vec<Move>,
    ) -> Result<SpaceBoard, String> {
        let app = &self.backend;
        app.store
            .edit_sections(&space_dir, moves, vec![])
            .map_err(|e| e.to_string())
    }

    async fn delete_sections(
        &self,
        space_dir: String,
        ids: Vec<String>,
    ) -> Result<SpaceBoard, String> {
        let app = &self.backend;
        app.store
            .edit_sections(&space_dir, vec![], ids)
            .map_err(|e| e.to_string())
    }

    async fn generate_session_title(
        &self,
        space_dir: String,
        provider: AgentProvider,
        prompt: String,
        response_snippet: Option<String>,
    ) -> Result<String, String> {
        let app = &self.backend;
        title::generate(
            app,
            &space_dir,
            provider,
            &prompt,
            response_snippet.as_deref(),
        )
        .await
        .map_err(|e| e.to_string())
    }

    async fn get_space_storage_summary(
        &self,
        space_dir: String,
    ) -> Result<SpaceStorageSummary, String> {
        let app = &self.backend;
        let backend = app.clone();
        tokio::task::spawn_blocking(move || backend.store.storage_summary(&space_dir))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
    }

    async fn cleanup_space_caches(
        &self,
        space_dir: String,
        options: CacheCleanupOptions,
    ) -> Result<SpaceStorageSummary, String> {
        let app = &self.backend;
        let backend = app.clone();
        tokio::task::spawn_blocking(move || backend.cleanup_space_caches(&space_dir, options))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
    }

    async fn compress_space_assets(
        &self,
        space_dir: String,
        request: CompressAssetsRequest,
    ) -> Result<CompressAssetsResult, String> {
        let app = &self.backend;
        let backend = app.clone();
        tokio::task::spawn_blocking(move || backend.compress_space_assets(&space_dir, request))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
    }

    async fn delete_scratch_paths(
        &self,
        space_dir: String,
        relative_paths: Vec<String>,
    ) -> Result<SpaceStorageSummary, String> {
        let app = &self.backend;
        let backend = app.clone();
        tokio::task::spawn_blocking(move || {
            backend
                .store
                .delete_scratch_paths(&space_dir, relative_paths)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
    }

    async fn sync_selection(
        &self,
        space_dir: String,
        selection: SelectionSnapshot,
    ) -> Result<(), String> {
        let handle = self.events.clone();
        self.backend
            .set_selection(&space_dir, selection.clone())
            .map_err(|e| e.to_string())?;
        let _ = handle.send(HostEvent::SelectionChanged(SelectionChangedEvent {
            space_dir,
            selection,
        }));
        Ok(())
    }

    async fn get_selection(&self, space_dir: String) -> Result<SelectionSnapshot, String> {
        let app = &self.backend;
        app.store.selection(&space_dir).map_err(|e| e.to_string())
    }

    async fn list_run_logs(&self, space_dir: String) -> Result<Vec<RunLogEntry>, String> {
        runs::list(&space_dir).map_err(|e| e.to_string())
    }

    async fn get_run_log(&self, space_dir: String, run_id: String) -> Result<RunLogEntry, String> {
        runs::get(&space_dir, &run_id).map_err(|e| e.to_string())
    }

    async fn get_sessions(&self, space_dir: String) -> Result<Option<serde_json::Value>, String> {
        runs::read_sessions(&space_dir).map_err(|e| e.to_string())
    }

    async fn save_sessions(
        &self,
        space_dir: String,
        data: serde_json::Value,
    ) -> Result<(), String> {
        let app = &self.backend;
        runs::write_sessions(&space_dir, &data, &app.token).map_err(|e| e.to_string())
    }

    async fn list_workspace_files(
        &self,
        space_dir: String,
    ) -> Result<Vec<WorkspaceFileEntry>, String> {
        let app = &self.backend;
        app.store
            .list_workspace_files(&space_dir)
            .map_err(|e| e.to_string())
    }

    async fn get_workspaces(&self, space_dir: String) -> Result<Option<serde_json::Value>, String> {
        store::read_workspaces(&space_dir).map_err(|e| e.to_string())
    }

    async fn save_workspaces(
        &self,
        space_dir: String,
        data: serde_json::Value,
    ) -> Result<(), String> {
        store::write_workspaces(&space_dir, &data).map_err(|e| e.to_string())
    }

    async fn list_skills(&self, space_dir: Option<String>) -> Result<Vec<SkillEntry>, String> {
        let app = &self.backend;
        skills::list(&app.settings.dir().join("skills"), space_dir.as_deref())
            .map_err(|e| e.to_string())
    }

    async fn read_skill(
        &self,
        space_dir: Option<String>,
        scope: Option<SkillScope>,
        slug: String,
    ) -> Result<SkillDetail, String> {
        let app = &self.backend;
        skills::read(
            &app.settings.dir().join("skills"),
            space_dir.as_deref(),
            scope,
            &slug,
        )
        .map_err(|e| e.to_string())
    }

    async fn save_skill(
        &self,
        space_dir: Option<String>,
        scope: SkillScope,
        slug: String,
        content: String,
    ) -> Result<SkillDetail, String> {
        let app = &self.backend;
        skills::save(
            &app.settings.dir().join("skills"),
            space_dir.as_deref(),
            scope,
            &slug,
            &content,
        )
        .map_err(|e| e.to_string())
    }

    async fn delete_skill(
        &self,
        space_dir: Option<String>,
        scope: SkillScope,
        slug: String,
    ) -> Result<(), String> {
        let app = &self.backend;
        skills::delete(
            &app.settings.dir().join("skills"),
            space_dir.as_deref(),
            scope,
            &slug,
        )
        .map_err(|e| e.to_string())
    }

    async fn copy_skill(
        &self,
        space_dir: String,
        from: SkillScope,
        to: SkillScope,
        slug: String,
        overwrite: bool,
    ) -> Result<SkillEntry, String> {
        let app = &self.backend;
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

    async fn set_skill_enabled(
        &self,
        space_dir: String,
        slug: String,
        enabled: bool,
    ) -> Result<(), String> {
        skills::set_enabled(&space_dir, &slug, enabled).map_err(|e| e.to_string())
    }

    async fn import_skills_local(
        &self,
        space_dir: Option<String>,
        scope: SkillScope,
        source_dir: String,
        overwrite: bool,
    ) -> Result<Vec<SkillEntry>, String> {
        let app = &self.backend;
        skills::import_local(
            &app.settings.dir().join("skills"),
            space_dir.as_deref(),
            scope,
            std::path::Path::new(&source_dir),
            overwrite,
        )
        .map_err(|e| e.to_string())
    }

    async fn import_skills_github(
        &self,
        space_dir: Option<String>,
        scope: SkillScope,
        url: String,
        overwrite: bool,
    ) -> Result<Vec<SkillEntry>, String> {
        let app = &self.backend;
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

    async fn list_external_skill_sources(&self) -> Result<Vec<ExternalSkillSource>, String> {
        Ok(skills::list_external_sources())
    }

    async fn list_space_skills(&self, space_dir: String) -> Result<Vec<SpaceSkillEntry>, String> {
        store::list_space_skills(&space_dir).map_err(|e| e.to_string())
    }

    async fn update_artifact_label(
        &self,
        space_dir: String,
        artifact_id: String,
        label: Option<String>,
    ) -> Result<SpaceBoard, String> {
        let app = &self.backend;
        app.store
            .update_artifact_label(&space_dir, &artifact_id, label)
            .map_err(|e| e.to_string())
    }

    async fn update_artifact_annotation(
        &self,
        space_dir: String,
        artifact_id: String,
        annotation: Option<String>,
    ) -> Result<SpaceBoard, String> {
        let app = &self.backend;
        app.store
            .update_artifact_annotation(&space_dir, &artifact_id, annotation)
            .map_err(|e| e.to_string())
    }

    async fn generate_image(
        &self,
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
        let app = &self.backend;
        async {
            app.generate(
                &space_dir,
                Generate {
                    section_id: None,
                    guide_rev: None,
                    model_id: Some(model_id),
                    prompt,
                    aspect_ratio,
                    image_size,
                    parent_ids,
                    ref_files: None,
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

    async fn save_pasted_image(
        &self,
        space_dir: String,
        filename: Option<String>,
        mime_type: String,
        bytes_base64: String,
    ) -> Result<WorkspaceFileEntry, String> {
        let app = &self.backend;
        app.store
            .save_pasted_image_base64(&space_dir, filename.as_deref(), &mime_type, &bytes_base64)
            .map_err(|e| e.to_string())
    }

    async fn steer_agent(
        &self,
        run_id: String,
        prompt: String,
        extra_images: Option<Vec<String>>,
    ) -> Result<SteerResult, String> {
        let app = &self.backend;
        app.steer_agent(&run_id, prompt, extra_images.unwrap_or_default())
            .map_err(|e| e.to_string())
    }

    async fn compact_agent_thread(
        &self,
        space_dir: String,
        thread_id: String,
        options: AgentRunOptions,
    ) -> Result<serde_json::Value, String> {
        let app = &self.backend;
        app.compact_agent_thread(space_dir, thread_id, options)
            .await
            .map_err(|e| e.to_string())
    }

    async fn run_agent(
        &self,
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
        let app = &self.backend;
        let options = AgentRunOptions {
            blind_mode: blind_mode.unwrap_or_default(),
            creator_mode: creator_mode.unwrap_or_default(),
            extra_images: extra_images.unwrap_or_default(),
            account_id,
            profile_id,
            auto_failover,
            references: references.unwrap_or_default(),
            handoff_context,
            provider,
            acp_provider_id,
            model,
            reasoning_effort,
            access_mode,
            fast_mode,
            ..Default::default()
        };
        let id = app
            .run(space_dir, prompt, thread_id, selection, options)
            .map_err(|e| e.to_string())?;
        Ok(serde_json::json!({"runId": id}))
    }

    async fn cancel_agent(&self, run_id: String) -> Result<(), String> {
        let app = &self.backend;
        async {
            app.cancel(&run_id);
            Ok(())
        }
        .await
        .map_err(|e: anyhow::Error| e.to_string())
    }

    async fn get_plugin_widget_url(
        &self,
        plugin_id: String,
        widget_id: String,
        popover: Option<bool>,
    ) -> Result<String, String> {
        let app = &self.backend;
        app.widget_url(&plugin_id, &widget_id, popover.unwrap_or_default())
    }

    async fn get_plugin_panel_url(
        &self,
        plugin_id: String,
        panel_id: String,
    ) -> Result<String, String> {
        let app = &self.backend;
        app.panel_url(&plugin_id, &panel_id)
    }

    async fn list_plugins(&self) -> Result<Vec<PluginInfo>, String> {
        let app = &self.backend;
        let startup = &self.plugins_startup;

        // The initial snapshot authorizes the dock to discard unavailable saved tiles.
        let _ready = startup.lock().await;
        Ok(app.plugins.list())
    }

    async fn list_marketplace_plugins(
        &self,
        registry_url: Option<String>,
        refresh: Option<bool>,
    ) -> Result<marketplace::MarketplaceCatalog, String> {
        let app = &self.backend;
        marketplace::list_catalog(
            app.settings.dir(),
            &app.plugins,
            registry_url.as_deref(),
            refresh.unwrap_or(false),
        )
        .await
        .map_err(|e| e.to_string())
    }

    async fn install_marketplace_plugin(
        &self,
        item_id: String,
        registry_url: Option<String>,
    ) -> Result<PluginInfo, String> {
        let app = &self.backend;
        let handle = self.events.clone();

        marketplace::install_from_marketplace(
            app.settings.dir(),
            &app.plugins,
            &item_id,
            registry_url.as_deref(),
            |event| {
                let _ = handle.send(HostEvent::MarketplaceProgress(event));
            },
        )
        .await
        .map_err(|e| e.to_string())
    }

    async fn uninstall_marketplace_plugin(&self, plugin_id: String) -> Result<(), String> {
        let app = &self.backend;
        marketplace::uninstall_managed(app.settings.dir(), &app.plugins, &plugin_id)
            .await
            .map_err(|e| e.to_string())
    }

    async fn install_plugin(&self, path: PathBuf) -> Result<PluginInfo, String> {
        let app = &self.backend;
        app.plugins.install(&path).await.map_err(|e| e.to_string())
    }

    async fn remove_plugin(&self, plugin_id: String) -> Result<(), String> {
        let app = &self.backend;
        app.plugins
            .remove(&plugin_id)
            .await
            .map_err(|e| e.to_string())
    }

    async fn set_plugin_enabled(
        &self,
        plugin_id: String,
        enabled: bool,
    ) -> Result<PluginInfo, String> {
        let app = &self.backend;
        app.plugins
            .set_enabled(&plugin_id, enabled)
            .await
            .map_err(|e| e.to_string())
    }

    async fn reload_plugin(&self, plugin_id: String) -> Result<PluginInfo, String> {
        let app = &self.backend;
        app.plugins
            .reload(&plugin_id)
            .await
            .map_err(|e| e.to_string())
    }

    async fn diagnose_plugin(&self, id: String) -> Result<PluginInfo, String> {
        let app = &self.backend;
        app.plugins.diagnose(&id).await.map_err(|e| e.to_string())
    }

    async fn update_plugin_config(
        &self,
        plugin_id: String,
        config: serde_json::Value,
    ) -> Result<PluginInfo, String> {
        let app = &self.backend;
        app.plugins
            .update_config(&plugin_id, config)
            .await
            .map_err(|e| e.to_string())
    }

    async fn get_plugin_logs(&self, plugin_id: String) -> Result<Vec<String>, String> {
        let app = &self.backend;
        app.plugins.logs(&plugin_id).map_err(|e| e.to_string())
    }

    async fn run_plugin_action(
        &self,
        plugin_id: String,
        action: String,
        params: Option<serde_json::Value>,
        space_dir: Option<String>,
    ) -> Result<serde_json::Value, String> {
        let app = &self.backend;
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

    async fn cancel_plugin_job(&self, plugin_id: String, job_id: String) -> Result<(), String> {
        let app = &self.backend;
        app.plugins
            .cancel_job(&plugin_id, &job_id)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn dispatch_and_events() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let settings = Settings::new(tmp.path().into());
        let id = identity(&settings)?;
        let host = HostRuntime::start(settings, String::new()).await?;
        macro_rules! rpc {
            ($name:literal, $args:tt) => {
                host.dispatch($name, json!($args))
                    .await
                    .map_err(anyhow::Error::msg)?
            };
        }
        assert_eq!(rpc!("get_host_info", {})["serverId"], id);
        assert!(rpc!("get_settings", {}).is_object());
        assert!(host
            .dispatch("create_space", json!({"title":".."}))
            .await
            .is_err());
        let board = rpc!("create_space",{"title":"test","customDir":tmp.path().join("board")});
        let dir = &board["spaceDir"];
        assert!(rpc!("list_spaces", {})
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["spaceDir"] == *dir));
        assert_eq!(rpc!("open_space",{"spaceDir":dir})["spaceDir"], *dir);
        let mut rx = host.subscribe();
        let note = rpc!("upsert_note",{"spaceDir":dir,"id":null,"text":"hello","x":4,"y":8});
        let section =
            rpc!("upsert_section",{"spaceDir":dir,"title":"work","x":1,"y":2,"w":500,"h":300});
        assert_eq!(section["title"], "work");
        rpc!("sync_selection",{"spaceDir":dir,"selection":{"artifactIds":[],"noteIds":[note["id"]]}});
        let mut boards = 0;
        let mut selected = false;
        while let Ok(e) = rx.try_recv() {
            match e {
                HostEvent::BoardChanged(b) if b.space_dir == *dir => boards += 1,
                HostEvent::SelectionChanged(e) => selected = e.selection.note_ids[0] == note["id"],
                _ => {}
            }
        }
        assert!(boards >= 2 && selected);
        assert_eq!(
            rpc!("get_board",{"spaceDir":dir})["notes"][0]["text"],
            "hello"
        );
        let (cancel, _rx) = tokio::sync::oneshot::channel();
        host.backend.begin_run(
            RunLogEntry {
                run_id: "live".into(),
                space_dir: dir.as_str().unwrap().into(),
                status: "running".into(),
                ..Default::default()
            },
            cancel,
        )?;
        assert_eq!(rpc!("list_active_runs",{"spaceDir":dir}), json!(["live"]));
        assert_eq!(rpc!("list_active_runs", {}), json!(["live"]));
        assert_eq!(rpc!("list_active_runs",{"spaceDir":"other"}), json!([]));
        host.backend.runs.lock().unwrap().remove("live");
        assert_eq!(rpc!("list_active_runs", {}), json!([]));
        host.shutdown().await;
        Ok(())
    }
}
