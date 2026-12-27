use anyhow::Result;
use serde_json::Value;
use sietch_core::{
    host::{DaemonInfo, HostEvent, HostRuntime},
    local_daemon::{Launcher, LocalDaemon},
    settings::Settings,
    store::Store,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tauri::{AppHandle, Manager};

pub struct LocalFiles {
    pub store: Store,
    pub settings: Settings,
}
#[derive(Clone)]
pub enum LocalHost {
    Daemon(Arc<LocalDaemon>),
    Embedded(Arc<HostRuntime>),
}
#[derive(serde::Serialize)]
pub struct DaemonStatus {
    mode: &'static str,
    #[serde(flatten)]
    pub info: DaemonInfo,
}
struct Connection {
    task: tokio::task::JoinHandle<()>,
}

impl LocalHost {
    pub fn status(&self) -> DaemonStatus {
        let (mode, info) = match self {
            Self::Daemon(d) => ("daemon", d.client().info.clone()),
            Self::Embedded(h) => ("embedded", h.info.clone()),
        };
        DaemonStatus { mode, info }
    }
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        match self {
            Self::Daemon(d) => d.call(method, params).await,
            Self::Embedded(h) => h.dispatch(method, params).await,
        }
    }
}

fn binary() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "sietchd.exe"
    } else {
        "sietchd"
    };
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target");
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    [
        std::env::current_exe().ok()?.with_file_name(name),
        target.join(profile).join(name),
        target
            .join(if cfg!(debug_assertions) {
                "release"
            } else {
                "debug"
            })
            .join(name),
    ]
    .into_iter()
    .find(|p| p.is_file())
}
async fn connect(settings: Settings) -> Result<LocalHost> {
    let launcher = Launcher {
        home: settings.dir().to_owned(),
        binary: binary(),
        port: None,
    };
    if let Some(d) = launcher.connect().await? {
        return Ok(LocalHost::Daemon(Arc::new(d)));
    }
    eprintln!("sietchd missing, using embedded host");
    Ok(LocalHost::Embedded(Arc::new(
        HostRuntime::start(settings, String::new()).await?,
    )))
}

fn emit(r: &crate::HostRegistry, event: HostEvent) {
    r.event("local", event)
}
pub fn setup(app: &mut tauri::App) -> Result<()> {
    let host = tauri::async_runtime::block_on(connect(Settings::home()?))?;
    let handle = tauri::async_runtime::block_on(crate::HostRegistry::start(
        app.handle().clone(),
        host.clone(),
        Settings::home()?.dir().to_owned(),
    ))?;
    app.manage(handle.clone());
    let connection = tauri::async_runtime::block_on(async {
        let task = match &host {
            LocalHost::Embedded(h) => {
                let mut rx = h.subscribe();
                tokio::spawn(async move {
                    loop {
                        match rx.recv().await {
                            Ok(event) => emit(&handle, event),
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                emit(&handle, HostEvent::DaemonResync(()))
                            }
                            Err(_) => break,
                        }
                    }
                })
            }
            LocalHost::Daemon(d) => {
                let d = d.clone();
                let mut client = d.client();
                let mut stream = client.subscribe().await.ok();
                tokio::spawn(async move {
                    let mut delay = Duration::from_millis(250);
                    loop {
                        if let Some(mut ws) = stream.take() {
                            while let Ok(event) = ws.next_event().await {
                                delay = Duration::from_millis(250);
                                emit(&handle, event);
                            }
                        }
                        handle.local_connected(false);
                        tokio::time::sleep(delay).await;
                        delay = (delay * 2).min(Duration::from_secs(10));
                        match d.reconnect(&client, |event| emit(&handle, event)).await {
                            Ok((next, ws)) => {
                                handle.local_connected(true);
                                client = next;
                                stream = Some(ws);
                            }
                            Err(e) => eprintln!("Daemon recovery: {e:#}"),
                        }
                    }
                })
            }
        };
        Connection { task }
    });
    app.manage(connection);
    app.manage(LocalFiles {
        store: Store::new(Arc::new(|_| {})),
        settings: Settings::home()?,
    });
    app.manage(host);
    Ok(())
}
pub fn exit(app: &AppHandle) {
    let conn = app.state::<Connection>();
    conn.task.abort();
    match app.state::<LocalHost>().inner() {
        LocalHost::Embedded(h) => tauri::async_runtime::block_on(h.shutdown()),
        LocalHost::Daemon(d)
            if std::env::var("SIETCH_STOP_DAEMON_ON_EXIT").as_deref() == Ok("1") =>
        {
            let Some(client) = d.owned() else { return };
            if let Err(e) = tauri::async_runtime::block_on(client.shutdown()) {
                eprintln!("Daemon shutdown failed: {e}")
            }
        }
        _ => {}
    }
}
