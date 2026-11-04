// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Shared lifecycle for embedded and standalone backends.
use super::*;

pub(super) const INTERRUPTED: &str = "Operation interrupted by backend shutdown; completed VM changes remain. Inspect live state before retrying.";
pub const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// Register before starting work, inside a Tokio runtime. Unix terminal
/// interrupts and service-manager termination use the same cleanup path.
pub struct ShutdownSignals {
    #[cfg(unix)]
    interrupt: tokio::signal::unix::Signal,
    #[cfg(unix)]
    terminate: tokio::signal::unix::Signal,
}
impl ShutdownSignals {
    pub fn new() -> Result<Self> {
        Ok(Self {
            #[cfg(unix)]
            interrupt: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?,
            #[cfg(unix)]
            terminate: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?,
        })
    }
    pub async fn wait(&mut self) {
        #[cfg(unix)]
        tokio::select! {
            _ = self.interrupt.recv() => {},
            _ = self.terminate.recv() => {},
        }
        #[cfg(not(unix))]
        if let Err(error) = tokio::signal::ctrl_c().await {
            eprintln!("shutdown signal: {error}");
        }
    }
}

/// Signal only the owned CLI/helper, never its VM workloads. Give the CLI a
/// short opportunity to unwind, then kill and reap it if it does not respond.
pub(super) async fn stop_child(child: &mut tokio::process::Child) -> Result<()> {
    if child.try_wait()?.is_some() {
        return Ok(());
    }
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(pid as i32),
            nix::sys::signal::Signal::SIGTERM,
        );
        if let Ok(result) = tokio::time::timeout(Duration::from_secs(1), child.wait()).await {
            result?;
            return Ok(());
        }
    }
    tokio::time::timeout(Duration::from_secs(1), child.kill())
        .await
        .context("timed out reaping child process")??;
    Ok(())
}

impl Service {
    /// Freeze admission before inspecting the action permit, including actions
    /// still resolving their target. This makes the desktop close decision
    /// independent of cached UI snapshots.
    pub fn prepare_close(&self) -> bool {
        let mut closing = self.closing.lock().unwrap();
        *closing = true;
        self.actions.available_permits() == 0
    }

    pub fn cancel_close(&self) {
        let mut closing = self.closing.lock().unwrap();
        if !self.stop.is_cancelled() {
            *closing = false;
        }
    }

    pub(super) fn acquire_action(&self) -> Result<tokio::sync::OwnedSemaphorePermit> {
        let closing = self.closing.lock().unwrap();
        ensure!(
            !*closing,
            ApiError::unavailable(
                "Backend is closing; cancel closing before starting another operation."
            )
        );
        self.actions
            .clone()
            .try_acquire_owned()
            .context(ApiError::conflict(
                "another stack operation is still running",
            ))
    }

    pub fn request_shutdown(&self) {
        let mut closing = self.closing.lock().unwrap();
        *closing = true;
        if !self.stop.is_cancelled() && self.actions.available_permits() == 0 {
            eprintln!("{INTERRUPTED}");
        }
        self.stop.cancel();
    }

    pub async fn shutdown(&self) -> Result<()> {
        self.request_shutdown();
        self.tasks.close();
        tokio::time::timeout(SHUTDOWN_TIMEOUT, async {
            tokio::join!(self.terminals.shutdown(), self.captures.shutdown());
            self.tasks.wait().await;
        })
        .await
        .context("backend cleanup exceeded five seconds")
    }

    pub async fn serve(self: Arc<Self>, listener: tokio::net::TcpListener) -> Result<()> {
        let router = self.router()?;
        let stop = self.stop.clone();
        let mut http = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(stop.cancelled_owned())
                .await
        });
        self.tasks.spawn(self.clone().poll());
        let early = tokio::select! {
            result = &mut http => Some(result),
            _ = self.stop.cancelled() => None,
        };
        let cleanup = self.shutdown().await;
        // Slow/disconnected HTTP clients cannot hold the process open forever.
        let served = if let Some(result) = early {
            result
                .context("HTTP task failed")?
                .map_err(anyhow::Error::from)
        } else {
            match tokio::time::timeout(Duration::from_secs(1), &mut http).await {
                Ok(result) => result
                    .context("HTTP task failed")?
                    .map_err(anyhow::Error::from),
                Err(_) => {
                    http.abort();
                    let _ = http.await;
                    Err(anyhow::anyhow!("HTTP drain exceeded one second"))
                }
            }
        };
        cleanup.and(served)
    }
}
