use sietch_core::{
    bridge::Backend,
    settings::Settings,
    store::{list_spaces as scan, Store},
    *,
};
use std::{path::PathBuf, sync::Arc};
use tauri::{Emitter, Manager, State};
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
    app: State<'_, Arc<Backend>>,
    space_dir: String,
    selection: SelectionSnapshot,
) -> Result<(), String> {
    async { app.store.select(&space_dir, selection) }
        .await
        .map_err(|e: anyhow::Error| e.to_string())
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
) -> Result<CanvasArtifact, String> {
    async {
        app.generate(
            &space_dir,
            Generate {
                model_id: Some(model_id),
                prompt,
                aspect_ratio,
                image_size,
                parent_ids,
                target_x,
                target_y,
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
) -> Result<serde_json::Value, String> {
    async {
        Ok(serde_json::json!({"runId":app.inner().run(space_dir,prompt,thread_id,selection)?}))
    }
    .await
    .map_err(|e: anyhow::Error| e.to_string())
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

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let board = app.handle().clone();
            let agent = board.clone();
            let store = Store::new(Arc::new(move |b| {
                let _ = board.emit("sietch:board-changed", &b);
            }));
            let backend = tauri::async_runtime::block_on(Backend::start(
                store,
                Settings::home()?,
                Arc::new(move |e| {
                    let _ = agent.emit("sietch:agent-event", &e);
                }),
            ))?;
            app.manage(backend);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            update_settings,
            list_spaces,
            create_space,
            open_space,
            rename_space,
            get_board,
            import_files,
            import_bytes,
            move_artifacts,
            delete_artifacts,
            move_notes,
            delete_notes,
            upsert_note,
            sync_selection,
            generate_image,
            run_agent,
            cancel_agent
        ])
        .build(tauri::generate_context!())
        .expect("Sietch startup failed")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                app.state::<Arc<Backend>>().cancel_all()
            }
        });
}
