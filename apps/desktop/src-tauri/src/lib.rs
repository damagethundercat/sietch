mod local_host;
mod registry;
mod traffic_lights;
use local_host::{DaemonStatus, LocalFiles, LocalHost};
use registry::HostRegistry;
use sietch_core::*;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{Emitter, Manager, State};

#[tauri::command]
async fn open_skills_folder(
    request: tauri::ipc::Request<'_>,
    app: State<'_, LocalFiles>,
    scope: SkillScope,
    space_dir: Option<String>,
    slug: Option<String>,
) -> Result<String, String> {
    if request_host(&request)? != "local" {
        return Err("원격 호스트의 로컬 폴더는 직접 열 수 없습니다".into());
    }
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
async fn open_space_skills_folder(
    request: tauri::ipc::Request<'_>,
    space_dir: String,
) -> Result<String, String> {
    if request_host(&request)? != "local" {
        return Err("원격 호스트의 로컬 폴더는 직접 열 수 없습니다".into());
    }
    let path = store::ensure_space_skills_dir(&space_dir).map_err(|e| e.to_string())?;
    open_default(&path)?;
    Ok(path)
}

#[tauri::command]
async fn open_space_folder(
    request: tauri::ipc::Request<'_>,
    app: State<'_, LocalFiles>,
    space_dir: String,
) -> Result<(), String> {
    if request_host(&request)? != "local" {
        return Err("원격 호스트의 로컬 폴더는 직접 열 수 없습니다".into());
    }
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
    registry: State<'_, Arc<HostRegistry>>,
    request: tauri::ipc::Request<'_>,
    app: State<'_, LocalFiles>,
    space_dir: String,
    artifact_id: String,
) -> Result<(), String> {
    let id = request_host(&request)?;
    let path = if id == "local" {
        resolve_artifact_asset_path(&app, &space_dir, &artifact_id)?
    } else {
        registry
            .download(id, &space_dir, &artifact_id)
            .await
            .map_err(|e| e.to_string())?
    };
    open_default(path.to_str().ok_or("Invalid path")?)
}

fn resolve_artifact_asset_path(
    app: &LocalFiles,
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
async fn reveal_artifact_in_folder(
    request: tauri::ipc::Request<'_>,
    app: State<'_, LocalFiles>,
    space_dir: String,
    artifact_id: String,
) -> Result<(), String> {
    if request_host(&request)? != "local" {
        return Err("원격 호스트의 로컬 폴더는 직접 열 수 없습니다".into());
    }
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
    registry: State<'_, Arc<HostRegistry>>,
    request: tauri::ipc::Request<'_>,
    app: State<'_, LocalFiles>,
    space_dir: String,
    artifact_id: String,
) -> Result<(), String> {
    let id = request_host(&request)?;
    let path = if id == "local" {
        resolve_artifact_asset_path(&app, &space_dir, &artifact_id)?
    } else {
        registry
            .download(id, &space_dir, &artifact_id)
            .await
            .map_err(|e| e.to_string())?
    };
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
        let settings = settings::Settings::home().map_err(|e| e.to_string())?;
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
    host_id: Option<String>,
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
        if let Some(id) = host_id {
            path.push_str(&format!("&host={}", encode_space(&id)));
        }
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
async fn broadcast_active_space(
    host_id: Option<String>,
    handle: tauri::AppHandle,
    space_dir: String,
) -> Result<(), String> {
    handle
        .emit(
            "sietch:space-changed",
            SpaceChangedEvent { space_dir, host_id },
        )
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn broadcast_focus_artifact(
    host_id: Option<String>,
    handle: tauri::AppHandle,
    space_dir: String,
    artifact_id: String,
) -> Result<(), String> {
    handle
        .emit(
            "sietch:focus-artifact",
            FocusArtifactEvent {
                host_id,
                space_dir,
                artifact_id,
            },
        )
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_daemon_status(host: State<'_, LocalHost>) -> DaemonStatus {
    host.status()
}

// Both transports use the core argument decoder.
macro_rules! host_commands {
    ($($name:ident),* $(,)?) => {$(
        #[tauri::command]
        async fn $name(
            host: State<'_, Arc<HostRegistry>>,
            request: tauri::ipc::Request<'_>,
        ) -> Result<serde_json::Value, String> {
            let tauri::ipc::InvokeBody::Json(params) = request.body() else {
                return Err("Expected JSON arguments".into());
            };
            let id = request_host(&request)?;
            let mut params = params.clone();
            if let Some(obj) = params.as_object_mut() {
                obj.remove("_hostId");
            }
            host.call(id, stringify!($name), params).await
        }
    )*}
}
host_commands!(
    get_remote_daemon_status,
    set_remote_access,
    create_pairing_offer,
    revoke_paired_client,
    spawn_terminal,
    write_terminal,
    resize_terminal,
    close_terminal,
    get_plugin_card_renderer_session,
    list_acp_providers,
    get_plugin_panel_session,
    get_panel_storage,
    set_panel_storage,
    list_plugin_docs,
    read_plugin_doc,
    write_plugin_doc,
    watch_space_docs,
    report_panel_diagnostics,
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
    upsert_section,
    move_sections,
    delete_sections,
    generate_session_title,
    get_space_storage_summary,
    cleanup_space_caches,
    compress_space_assets,
    delete_scratch_paths,
    sync_selection,
    get_selection,
    list_run_logs,
    get_run_log,
    get_sessions,
    save_sessions,
    list_workspace_files,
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
    list_space_skills,
    update_artifact_label,
    update_artifact_annotation,
    generate_image,
    save_pasted_image,
    steer_agent,
    compact_agent_thread,
    run_agent,
    cancel_agent,
    get_plugin_widget_url,
    get_plugin_panel_url,
    list_plugins,
    list_marketplace_plugins,
    install_marketplace_plugin,
    uninstall_marketplace_plugin,
    install_plugin,
    remove_plugin,
    set_plugin_enabled,
    reload_plugin,
    diagnose_plugin,
    update_plugin_config,
    get_plugin_logs,
    run_plugin_action,
    cancel_plugin_job,
    list_active_runs,
    get_host_info
);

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
            local_host::setup(app)?;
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
            get_daemon_status,
            list_hosts,
            pair_remote_host,
            remove_remote_host,
            reconnect_remote_host,
            rename_remote_host,
            list_host_spaces,
            get_proxy_info,
            get_remote_daemon_status,
            set_remote_access,
            create_pairing_offer,
            revoke_paired_client,
            list_active_runs,
            get_host_info,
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
                local_host::exit(app);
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
fn request_host<'a>(req: &'a tauri::ipc::Request<'_>) -> Result<&'a str, String> {
    let tauri::ipc::InvokeBody::Json(v) = req.body() else {
        return Err("Expected JSON".into());
    };
    match v.get("_hostId") {
        None | Some(serde_json::Value::Null) => Ok("local"),
        Some(id) => id.as_str().ok_or("Invalid host".into()),
    }
}
#[tauri::command]
fn list_hosts(r: State<'_, Arc<HostRegistry>>) -> Vec<HostEntry> {
    r.list()
}
#[tauri::command]
fn get_proxy_info(r: State<'_, Arc<HostRegistry>>) -> ProxyInfo {
    r.proxy.clone()
}
#[tauri::command]
async fn pair_remote_host(
    r: State<'_, Arc<HostRegistry>>,
    offer_uri: String,
    name: Option<String>,
) -> Result<HostEntry, String> {
    r.pair(offer_uri, name).await.map_err(|e| e.to_string())
}
#[tauri::command]
fn remove_remote_host(r: State<'_, Arc<HostRegistry>>, host_id: String) -> Result<(), String> {
    r.remove(&host_id).map_err(|e| e.to_string())
}
#[tauri::command]
async fn reconnect_remote_host(
    r: State<'_, Arc<HostRegistry>>,
    host_id: String,
) -> Result<HostEntry, String> {
    r.launch(&host_id, None).map_err(|e| e.to_string())
}
#[tauri::command]
fn rename_remote_host(
    r: State<'_, Arc<HostRegistry>>,
    host_id: String,
    name: String,
) -> Result<HostEntry, String> {
    r.rename(&host_id, name).map_err(|e| e.to_string())
}
#[tauri::command]
async fn list_host_spaces(
    r: State<'_, Arc<HostRegistry>>,
    host_id: String,
) -> Result<Vec<SpaceSummary>, String> {
    serde_json::from_value(
        r.call(&host_id, "list_spaces", serde_json::json!({}))
            .await?,
    )
    .map_err(|e| e.to_string())
}
