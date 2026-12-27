//! Local daemon discovery and recovery shared by the desktop and process tests.
use crate::{
    daemon_client::{DaemonClient, Events},
    host::HostEvent,
};
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, RwLock},
    time::{Duration, UNIX_EPOCH},
};
use tokio::{
    sync::Mutex,
    time::{sleep, timeout},
};

// A locally replaced binary may retain the same package version.
pub fn build_id(path: &Path) -> Result<String> {
    let meta = path.metadata()?;
    Ok(format!(
        "{}-{}",
        meta.len(),
        meta.modified()?.duration_since(UNIX_EPOCH)?.as_nanos()
    ))
}
pub(crate) fn lock_available(home: &Path) -> Result<bool> {
    let file = match fs::File::options()
        .read(true)
        .write(true)
        .open(home.join("daemon.lock"))
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
        Err(e) => return Err(e.into()),
    };
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(fs::TryLockError::WouldBlock) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub struct Launcher {
    pub home: PathBuf,
    pub binary: Option<PathBuf>,
    pub port: Option<u16>,
}
struct Instance {
    client: Arc<DaemonClient>,
    spawned: bool,
}
pub struct LocalDaemon {
    launcher: Launcher,
    current: RwLock<Instance>,
    recovering: Mutex<()>,
}

impl Launcher {
    async fn probe(&self) -> Option<DaemonClient> {
        let d = DaemonClient::read(&self.home).ok()?;
        // Discovery and authentication must describe the same process. A persistent
        // server ID alone cannot distinguish a stale token from its replacement.
        d.verify().await.ok()?;
        Some(d)
    }

    fn spawn(&self, path: &Path) -> Result<std::process::Child> {
        fs::create_dir_all(&self.home)?;
        let log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.home.join("daemon.log"))?;
        let mut cmd = Command::new(path);
        cmd.arg("run")
            .arg("--home")
            .arg(&self.home)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log);
        if let Some(port) = self.port {
            cmd.arg("--port").arg(port.to_string());
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000 | 0x200);
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        Ok(cmd.spawn()?)
    }

    async fn acquire(&self) -> Result<Option<Instance>> {
        let expected = self.binary.as_deref().map(build_id).transpose()?;
        let mut child: Option<std::process::Child> = None;
        let mut attempts = 0;
        let mut upgraded = false;
        loop {
            if let Some(d) = self.probe().await {
                let spawned = child.as_ref().is_some_and(|p| p.id() == d.info.pid);
                if d.info.version == env!("CARGO_PKG_VERSION")
                    && (expected.is_none() || expected == d.info.build_id)
                {
                    if let Some(mut child) = child.take() {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                    }
                    return Ok(Some(Instance {
                        client: Arc::new(d),
                        spawned,
                    }));
                }
                ensure!(
                    !upgraded && !spawned && self.binary.is_some(),
                    "Incompatible sietchd {}. Install the matching daemon binary.",
                    d.info.version
                );
                let runs = d.call("list_active_runs", serde_json::json!({})).await
                    .map_err(anyhow::Error::msg)
                    .context("Cannot verify active runs before upgrade. Stop the old sietchd manually when idle")?;
                ensure!(
                    runs.as_array().is_some_and(Vec::is_empty),
                    "Cannot upgrade sietchd while runs are active. Retry when they finish."
                );
                d.shutdown_and_wait(&self.home)
                    .await
                    .context("Failed to stop old sietchd for upgrade")?;
                upgraded = true;
                continue;
            }
            let Some(path) = self.binary.as_ref() else {
                ensure!(
                    lock_available(&self.home)?,
                    "A running daemon could not be authenticated"
                );
                return Ok(None);
            };
            if let Some(status) = child.as_mut().map(|p| p.try_wait()).transpose()?.flatten() {
                ensure!(
                    status.success(),
                    "sietchd exited with {status}. See {}",
                    self.home.join("daemon.log").display()
                );
                child = None;
            }
            if child.is_none() && lock_available(&self.home)? {
                ensure!(
                    attempts < 3,
                    "sietchd exited repeatedly. See {}",
                    self.home.join("daemon.log").display()
                );
                child = Some(self.spawn(path)?);
                attempts += 1;
            }
            sleep(Duration::from_millis(100)).await;
        }
    }
    async fn ready(&self) -> Result<Option<Instance>> {
        timeout(Duration::from_secs(10), self.acquire())
            .await
            .with_context(|| {
                format!(
                    "Timed out authenticating sietchd. See {}",
                    self.home.join("daemon.log").display()
                )
            })?
    }
    pub async fn connect(self) -> Result<Option<LocalDaemon>> {
        Ok(self.ready().await?.map(|instance| LocalDaemon {
            launcher: self,
            current: RwLock::new(instance),
            recovering: Mutex::new(()),
        }))
    }
}
impl LocalDaemon {
    pub fn client(&self) -> Arc<DaemonClient> {
        self.current.read().unwrap().client.clone()
    }
    pub fn owned(&self) -> Option<Arc<DaemonClient>> {
        let current = self.current.read().unwrap();
        current.spawned.then(|| current.client.clone())
    }
    pub async fn recover(&self, failed: &Arc<DaemonClient>) -> Result<Arc<DaemonClient>> {
        let _guard = self.recovering.lock().await;
        let current = self.client();
        if !Arc::ptr_eq(failed, &current) || current.verify().await.is_ok() {
            return Ok(current);
        }
        let next = self
            .launcher
            .ready()
            .await?
            .context("No local daemon available")?;
        let client = next.client.clone();
        *self.current.write().unwrap() = next;
        Ok(client)
    }
    pub async fn reconnect(
        &self,
        failed: &Arc<DaemonClient>,
        emit: impl FnOnce(HostEvent),
    ) -> Result<(Arc<DaemonClient>, Events)> {
        let client = self.recover(failed).await?;
        let stream = client.subscribe().await?;
        // Subscribe before asking for new snapshots, so concurrent changes are buffered.
        emit(HostEvent::DaemonResync(()));
        Ok((client, stream))
    }
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let client = self.client();
        // Only repeat reads. A lost reply does not mean a mutation failed.
        let retry = matches!(
            method,
            "get_host_info"
                | "get_settings"
                | "get_board"
                | "get_sessions"
                | "list_active_runs"
                | "list_spaces"
                | "list_plugins"
        )
        .then(|| params.clone());
        let result = client.call(method, params).await;
        if result.is_err() {
            let next = self.recover(&client).await.map_err(|e| format!("{e:#}"))?;
            if let Some(params) = retry.filter(|_| !Arc::ptr_eq(&client, &next)) {
                return next.call(method, params).await;
            }
        }
        result
    }
}
