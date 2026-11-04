// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Authenticated, bounded PTY sessions. Only stack-owned VMs may be opened.
use super::*;
use axum::extract::Query;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    sync::{
        Mutex as StdMutex,
        atomic::{AtomicU64, Ordering},
    },
};

const CAPACITY: usize = 256 * 1024;
const IDLE_SECONDS: u64 = 600;

#[derive(Default)]
pub(super) struct Sessions(Mutex<BTreeMap<String, Arc<Session>>>);
impl Sessions {
    pub async fn shutdown(&self) {
        let sessions = std::mem::take(&mut *self.0.lock().await);
        let _ = tokio::task::spawn_blocking(move || {
            for session in sessions.into_values() {
                session.io.lock().unwrap().take();
            }
        })
        .await;
    }
    pub async fn reap(&self) {
        self.0
            .lock()
            .await
            .retain(|_, s| now().saturating_sub(s.touched.load(Ordering::Relaxed)) < IDLE_SECONDS);
    }
    async fn get(&self, id: &str) -> Result<Arc<Session>> {
        let session = self
            .0
            .lock()
            .await
            .get(id)
            .cloned()
            .context(ApiError::not_found(
                "terminal closed or expired; reconnect to the VM",
            ))?;
        session.touched.store(now(), Ordering::Relaxed);
        Ok(session)
    }
}
struct Io {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
}
impl Drop for Io {
    fn drop(&mut self) {
        // Inspect under the same lock as the reaper so we never signal a reused PID.
        if matches!(self.child.try_wait(), Ok(None)) {
            #[cfg(unix)]
            if let Some(pid) = self.child.process_id() {
                let _ = nix::sys::signal::killpg(
                    nix::unistd::Pid::from_raw(pid as i32),
                    nix::sys::signal::Signal::SIGHUP,
                );
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
struct Session {
    io: Arc<StdMutex<Option<Io>>>,
    output: Arc<StdMutex<Output>>,
    touched: AtomicU64,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.io.lock().unwrap().take();
    }
}
struct Output {
    bytes: VecDeque<u8>,
    end: u64,
    running: bool,
    exit_code: Option<u32>,
    error: Option<String>,
}
impl Output {
    fn append(&mut self, bytes: &[u8]) {
        self.bytes.extend(bytes);
        self.end += bytes.len() as u64;
        if self.bytes.len() > CAPACITY {
            self.bytes.drain(..self.bytes.len() - CAPACITY);
        }
    }
    fn read(&self, after: u64) -> Result<TerminalOutput> {
        ensure!(
            after <= self.end,
            ApiError::invalid("invalid terminal output cursor")
        );
        let start = self.end - self.bytes.len() as u64;
        let from = after.max(start);
        let data: Vec<_> = self
            .bytes
            .iter()
            .skip((from - start) as usize)
            .take(32 * 1024)
            .copied()
            .collect();
        Ok(TerminalOutput {
            next_offset: from + data.len() as u64,
            data,
            truncated: after < start,
            running: self.running,
            exit_code: self.exit_code,
            error: self.error.clone(),
        })
    }
}
fn size(size: TerminalSize) -> Result<PtySize> {
    ensure!(
        (2..=200).contains(&size.rows) && (20..=400).contains(&size.cols),
        ApiError::invalid("terminal size must be 2–200 rows and 20–400 columns")
    );
    Ok(PtySize {
        rows: size.rows,
        cols: size.cols,
        pixel_width: 0,
        pixel_height: 0,
    })
}
fn spawn(config: &Config, vm: &str, dimensions: TerminalSize) -> Result<Session> {
    let pair = native_pty_system().openpty(size(dimensions)?)?;
    let mut reader = pair.master.try_clone_reader()?;
    let writer = pair.master.take_writer()?;
    let mut command = CommandBuilder::new(&config.vm_bin);
    command.args(["shell", vm]);
    command.env("TERM", "xterm-256color");
    let child = pair
        .slave
        .spawn_command(command)
        .context(ApiError::unavailable("cannot open VM shell"))?;
    drop(pair.slave);
    let output = Arc::new(StdMutex::new(Output {
        bytes: VecDeque::new(),
        end: 0,
        running: true,
        exit_code: None,
        error: None,
    }));
    let capture = output.clone();
    let reader = std::thread::spawn(move || {
        let mut buf = [0; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => capture.lock().unwrap().append(&buf[..n]),
                // Linux PTYs report EIO when the slave closes.
                Err(e) if e.raw_os_error() == Some(5) => break,
                Err(e) => {
                    capture.lock().unwrap().error = Some(e.to_string());
                    break;
                }
            }
        }
    });
    let io = Arc::new(StdMutex::new(Some(Io {
        master: pair.master,
        writer,
        child,
    })));
    let weak = Arc::downgrade(&io);
    let capture = output.clone();
    std::thread::spawn(move || {
        let result = loop {
            let Some(io) = weak.upgrade() else {
                break Ok(None);
            };
            let result = {
                let mut guard = io.lock().unwrap();
                match guard.as_mut() {
                    Some(io) => io.child.try_wait(),
                    None => break Ok(None),
                }
            };
            drop(io);
            match result {
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                result => break result,
            }
        };
        let reader_result = reader.join();
        let mut output = capture.lock().unwrap();
        output.running = false;
        match result {
            Ok(status) => output.exit_code = status.map(|s| s.exit_code()),
            Err(e) => output.error = Some(e.to_string()),
        }
        if reader_result.is_err() {
            output.error = Some("terminal output reader failed".into());
        }
    });
    Ok(Session {
        io,
        output,
        touched: AtomicU64::new(now()),
    })
}

pub(super) async fn create(
    State(service): State<Arc<Service>>,
    ApiPath(id): ApiPath<String>,
    ApiJson(request): ApiJson<TerminalCreate>,
) -> ApiResult<TerminalSession> {
    size(request.size)?;
    let (vm, state) = service.resolve_vm(&id, &request.name).await?;
    if state != "running" {
        return Err(ApiError::conflict(
            "start the VM before opening its terminal",
        ));
    }
    service.terminals.reap().await;
    let mut sessions = service.terminals.0.lock().await;
    if service.stop.is_cancelled() {
        return Err(ApiError::unavailable("Backend is shutting down."));
    }
    let config = service.config.clone();
    let session = tokio::task::spawn_blocking(move || spawn(&config, &vm, request.size))
        .await
        .map_err(anyhow::Error::from)??;
    let id = uuid::Uuid::new_v4().to_string();
    sessions.insert(id.clone(), Arc::new(session));
    Ok(Json(TerminalSession { id }))
}
#[derive(serde::Deserialize)]
pub(super) struct Cursor {
    #[serde(default)]
    after: u64,
}
pub(super) async fn read(
    State(service): State<Arc<Service>>,
    ApiPath(id): ApiPath<String>,
    cursor: std::result::Result<Query<Cursor>, axum::extract::rejection::QueryRejection>,
) -> ApiResult<TerminalOutput> {
    let Query(cursor) = cursor.map_err(ApiError::invalid)?;
    let session = service.terminals.get(&id).await?;
    let output = session.output.lock().unwrap().read(cursor.after)?;
    Ok(Json(output))
}
pub(super) async fn input(
    State(service): State<Arc<Service>>,
    ApiPath(id): ApiPath<String>,
    ApiJson(request): ApiJson<TerminalInput>,
) -> ApiResult<bool> {
    if request.data.len() > 4096 {
        return Err(ApiError::invalid("terminal input exceeds 4096 bytes"));
    }
    let dimensions = request.size.map(size).transpose()?;
    let session = service.terminals.get(&id).await?;
    tokio::task::spawn_blocking(move || -> Result<()> {
        ensure!(
            session.output.lock().unwrap().running,
            ApiError::conflict("terminal process has exited")
        );
        let mut guard = session.io.lock().unwrap();
        let io = guard
            .as_mut()
            .context(ApiError::conflict("terminal closed"))?;
        if let Some(dimensions) = dimensions {
            io.master.resize(dimensions)?;
        }
        io.writer.write_all(&request.data)?;
        io.writer.flush()?;
        Ok(())
    })
    .await
    .map_err(anyhow::Error::from)??;
    Ok(Json(true))
}
pub(super) async fn close(
    State(service): State<Arc<Service>>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<bool> {
    if let Some(session) = service.terminals.0.lock().await.remove(&id) {
        tokio::task::spawn_blocking(move || {
            session.io.lock().unwrap().take();
        })
        .await
        .map_err(anyhow::Error::from)?;
    }
    Ok(Json(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_is_bounded_and_cursor_reports_lost_bytes() {
        let mut output = Output {
            bytes: VecDeque::new(),
            end: 0,
            running: true,
            exit_code: None,
            error: None,
        };
        output.append(&vec![b'x'; CAPACITY + 7]);
        let chunk = output.read(0).unwrap();
        assert!(chunk.truncated);
        assert_eq!(chunk.next_offset, 7 + chunk.data.len() as u64);
        assert!(!output.read(chunk.next_offset).unwrap().truncated);
        assert!(output.read(output.end + 1).is_err());
        assert_eq!(output.bytes.len(), CAPACITY);
    }
}
