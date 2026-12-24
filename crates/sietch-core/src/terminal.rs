use crate::{TerminalDataEvent, TerminalExitEvent, TerminalInfo};
use anyhow::{ensure, Context, Result};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use std::{
    collections::HashMap,
    io::{Read, Write},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
};

struct TermHandle {
    master: Option<Box<dyn MasterPty + Send>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    #[cfg(unix)]
    child: Arc<Mutex<Box<dyn portable_pty::Child + Send + Sync>>>,
    #[cfg(windows)]
    killer: Box<dyn portable_pty::ChildKiller + Send + Sync>,
    active: Arc<AtomicBool>,
}
impl TermHandle {
    fn stop(self) {
        self.active.store(false, Ordering::Release);
        drop(self.writer);
        #[cfg(windows)]
        {
            let mut killer = self.killer;
            let _ = killer.kill();
        }
        #[cfg(unix)]
        {
            let mut child = self.child.lock().unwrap();
            if !matches!(child.try_wait(), Ok(Some(_))) {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

#[derive(Default)]
pub struct TerminalManager {
    handles: Arc<Mutex<HashMap<String, TermHandle>>>,
    lifecycle: Mutex<()>,
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols: cols.clamp(20, 500),
        rows: rows.clamp(5, 200),
        pixel_width: 0,
        pixel_height: 0,
    }
}
#[cfg(windows)]
fn command(shell: Option<&str>) -> Result<(String, CommandBuilder)> {
    let name = match shell {
        Some("cmd") => "cmd.exe".to_owned(),
        Some("pwsh") => "pwsh.exe".to_owned(),
        Some("git-bash") => {
            let path = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
                .into_iter()
                .filter_map(std::env::var_os)
                .map(std::path::PathBuf::from)
                .flat_map(|root| {
                    [
                        root.join(r"Git\bin\bash.exe"),
                        root.join(r"Programs\Git\bin\bash.exe"),
                    ]
                })
                .chain(
                    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                        .map(|p| p.join("bash.exe")),
                )
                .find(|p| p.is_file())
                .context("Git Bash not found")?;
            path.to_string_lossy().into_owned()
        }
        _ => "powershell.exe".to_owned(),
    };
    let mut cmd = CommandBuilder::new(&name);
    if matches!(name.as_str(), "powershell.exe" | "pwsh.exe") {
        cmd.arg("-NoLogo");
    }
    Ok((name, cmd))
}
#[cfg(unix)]
fn command(shell: Option<&str>) -> Result<(String, CommandBuilder)> {
    let fallback = if cfg!(target_os = "macos") {
        "/bin/zsh"
    } else {
        "/bin/bash"
    };
    let env = std::env::var("SHELL").ok();
    let name = shell
        .or(env.as_deref().filter(|s| !s.is_empty()))
        .unwrap_or(fallback);
    ensure!(
        !name.is_empty()
            && !name.starts_with('-')
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"/._-".contains(&c))
            && (!name.contains('/') || Path::new(name).is_absolute()),
        "Invalid shell"
    );
    Ok((name.into(), CommandBuilder::new(name)))
}

// Retain only an incomplete trailing code point. Invalid interior bytes are lossy.
fn decode(carry: &mut Vec<u8>, chunk: &[u8]) -> String {
    carry.extend_from_slice(chunk);
    let mut offset = 0;
    let end = loop {
        match std::str::from_utf8(&carry[offset..]) {
            Ok(_) => break carry.len(),
            Err(e) => match e.error_len() {
                Some(n) => offset += e.valid_up_to() + n,
                None => break offset + e.valid_up_to(),
            },
        }
    };
    let text = String::from_utf8_lossy(&carry[..end]).into_owned();
    carry.drain(..end);
    text
}

impl TerminalManager {
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        &self,
        id: Option<String>,
        cwd: &str,
        cols: u16,
        rows: u16,
        shell: Option<&str>,
        on_data: Arc<dyn Fn(TerminalDataEvent) + Send + Sync>,
        on_exit: Arc<dyn Fn(TerminalExitEvent) + Send + Sync>,
    ) -> Result<TerminalInfo> {
        ensure!(Path::new(cwd).is_dir(), "Invalid terminal directory");
        let id = id.unwrap_or_else(crate::store::id);
        ensure!(
            (1..=64).contains(&id.len())
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)),
            "Invalid terminal id"
        );
        let (shell, mut cmd) = command(shell)?;
        cmd.cwd(cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        let _guard = self.lifecycle.lock().unwrap();
        self.remove(&id);
        let pair = native_pty_system().openpty(size(cols, rows))?;
        let mut reader = pair.master.try_clone_reader()?;
        let writer = Arc::new(Mutex::new(pair.master.take_writer()?));
        let child = pair.slave.spawn_command(cmd)?;
        #[cfg(unix)]
        let child = Arc::new(Mutex::new(child));
        drop(pair.slave);
        let active = Arc::new(AtomicBool::new(true));
        let handles = self.handles.clone();
        handles.lock().unwrap().insert(
            id.clone(),
            TermHandle {
                master: Some(pair.master),
                writer,
                #[cfg(unix)]
                child: child.clone(),
                #[cfg(windows)]
                killer: child.clone_killer(),
                active: active.clone(),
            },
        );
        let info = TerminalInfo {
            id: id.clone(),
            shell,
            cwd: cwd.into(),
        };
        let read_id = id.clone();
        let reading = active.clone();
        let output = thread::spawn(move || {
            let mut buf = [0; 4096];
            let mut carry = Vec::new();
            while reading.load(Ordering::Acquire) {
                let data = match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => decode(&mut carry, &buf[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                if !data.is_empty() && reading.load(Ordering::Acquire) {
                    on_data(TerminalDataEvent {
                        id: read_id.clone(),
                        data,
                    });
                }
            }
        });
        thread::spawn(move || {
            // ConPTY keeps the output pipe open until the master is dropped.
            #[cfg(windows)]
            let exit_code = {
                let mut child = child;
                child.wait().ok().map(|s| s.exit_code())
            };
            #[cfg(unix)]
            let _ = output.join();
            #[cfg(unix)]
            // Leave the child available to close() even if EOF precedes process exit.
            let exit_code = loop {
                if !active.load(Ordering::Acquire) {
                    return;
                }
                match child.lock().unwrap().try_wait() {
                    Ok(Some(status)) => break Some(status.exit_code()),
                    Err(_) => break None,
                    Ok(None) => {}
                }
                thread::sleep(std::time::Duration::from_millis(10));
            };
            #[cfg(windows)]
            {
                // Keep the generation registered until the reader drains all output.
                let master = handles
                    .lock()
                    .unwrap()
                    .get_mut(&id)
                    .filter(|h| Arc::ptr_eq(&h.active, &active))
                    .and_then(|h| h.master.take());
                drop(master);
                let _ = output.join();
            }
            let handle = {
                let mut map = handles.lock().unwrap();
                if !map
                    .get(&id)
                    .is_some_and(|h| Arc::ptr_eq(&h.active, &active))
                {
                    return;
                }
                map.remove(&id)
            };
            drop(handle);

            on_exit(TerminalExitEvent { id, exit_code });
        });
        Ok(info)
    }
    pub fn write(&self, id: &str, data: &str) -> Result<()> {
        let writer = self
            .handles
            .lock()
            .unwrap()
            .get(id)
            .context("Unknown terminal")?
            .writer
            .clone();
        let mut writer = writer.lock().unwrap();
        writer.write_all(data.as_bytes())?;
        writer.flush()?;
        Ok(())
    }
    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<()> {
        self.handles
            .lock()
            .unwrap()
            .get(id)
            .context("Unknown terminal")?
            .master
            .as_ref()
            .context("Terminal exited")?
            .resize(size(cols, rows))
    }
    fn remove(&self, id: &str) {
        let handle = self.handles.lock().unwrap().remove(id);
        if let Some(h) = handle {
            h.stop()
        }
    }
    pub fn close(&self, id: &str) {
        let _guard = self.lifecycle.lock().unwrap();
        self.remove(id)
    }
    pub fn close_all(&self) {
        let _guard = self.lifecycle.lock().unwrap();
        let handles = std::mem::take(&mut *self.handles.lock().unwrap());
        for h in handles.into_values() {
            h.stop()
        }
    }
}
impl Drop for TerminalManager {
    fn drop(&mut self) {
        self.close_all()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_korean() {
        let mut carry = vec![];
        let text = "?? ???";
        let decoded: String = text
            .as_bytes()
            .chunks(1)
            .map(|chunk| decode(&mut carry, chunk))
            .collect();
        assert_eq!(decoded, text);
        assert!(carry.is_empty());
    }
    #[test]
    fn interactive_shell() {
        use std::{sync::mpsc::channel, time::Duration};
        let tmp = tempfile::tempdir().unwrap();
        let manager = TerminalManager::default();
        let (tx, rx) = channel();
        let (done, exit) = channel();
        let shell = if cfg!(windows) { "cmd" } else { "/bin/sh" };
        let spawn = || {
            let tx = tx.clone();
            let done = done.clone();
            manager
                .spawn(
                    Some("test".into()),
                    tmp.path().to_str().unwrap(),
                    80,
                    25,
                    Some(shell),
                    Arc::new(move |e| {
                        let _ = tx.send(e.data);
                    }),
                    Arc::new(move |e| {
                        let _ = done.send(e.exit_code);
                    }),
                )
                .unwrap()
        };
        spawn();
        let id = spawn().id;
        manager.resize(&id, 100, 30).unwrap();
        // ConPTY requests the initial cursor position from the terminal emulator.
        #[cfg(windows)]
        {
            let first = rx.recv_timeout(Duration::from_secs(8)).unwrap();
            if first.contains("\x1b[6n") {
                manager.write(&id, "\x1b[1;1R").unwrap();
            }
        }
        manager.write(&id, "echo SIETCH_PTY_OK\r").unwrap();
        let mut output = String::new();
        while !output.contains("SIETCH_PTY_OK") {
            output.push_str(&rx.recv_timeout(Duration::from_secs(8)).unwrap());
        }
        manager.write(&id, "exit 7\r").unwrap();
        assert_eq!(exit.recv_timeout(Duration::from_secs(8)).unwrap(), Some(7));
        spawn();
        manager.close(&id);
        assert!(manager.write(&id, "x").is_err());
    }
}
