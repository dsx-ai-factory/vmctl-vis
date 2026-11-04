// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Private, authenticated X11 display. Only the child receives its environment;
//! the caller's desktop and the supervisor's process environment stay unchanged.
use anyhow::{Context, Result, bail, ensure};
use nix::{
    sys::signal::{Signal, kill},
    unistd::Pid,
};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

struct Display(Child);
impl Drop for Display {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_some() {
            return;
        }
        let _ = kill(Pid::from_raw(self.0.id() as i32), Signal::SIGTERM);
        for _ in 0..100 {
            if self.0.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn run(scenario: &Path, xvfb: &Path) -> Result<()> {
    let config = vmctl_vis_scenario::config::Config::parse(&fs::read_to_string(scenario)?)?;
    let [width, height] = config.presentation.viewport;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut signals = {
        let _entered = runtime.enter();
        vmctl_vis_server::ShutdownSignals::new()?
    };
    let directory = tempfile::Builder::new()
        .prefix("vmctl-vis-display-")
        .tempdir()?;
    let authority = directory.path().join("Xauthority");
    // Xauthority FamilyWild works with the display number Xvfb chooses later.
    // The temp directory is 0700; the cookie never appears in arguments or logs.
    let mut cookie = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut cookie)?;
    let mut file = File::create(&authority)?;
    file.write_all(&65535u16.to_be_bytes())?;
    for field in [&b""[..], &b""[..], &b"MIT-MAGIC-COOKIE-1"[..], &cookie[..]] {
        file.write_all(&(field.len() as u16).to_be_bytes())?;
        file.write_all(field)?;
    }
    drop(file);
    let log = directory.path().join("Xvfb.log");
    let mut display = Display(
        Command::new(xvfb)
            .args([
                "-displayfd",
                "1",
                "-screen",
                "0",
                &format!("{width}x{height}x24"),
                "-nolisten",
                "tcp",
                "-auth",
            ])
            .arg(&authority)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(File::create(&log)?)
            .spawn()
            .context("Cannot start Xvfb; install xvfb or set --scenario-xvfb")?,
    );
    let stdout = display.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut number = String::new();
        let result = BufReader::new(stdout)
            .read_line(&mut number)
            .map(|_| number);
        let _ = tx.send(result);
    });
    let number = rx
        .recv_timeout(Duration::from_secs(10))
        .context("Xvfb did not become ready within 10 seconds")??;
    let number: u32 = number.trim().parse().with_context(|| {
        format!(
            "Xvfb failed to start: {}",
            fs::read_to_string(&log).unwrap_or_default().trim()
        )
    })?;
    let display_name = format!(":{number}");
    println!("Headless display: {display_name} ({width}x{height})");
    runtime.block_on(async {
        let mut child = tokio::process::Command::new(std::env::current_exe()?)
            .args(std::env::args_os().skip(1))
            .env("VMCTL_VIS_HEADLESS_CHILD", "1")
            .env("DISPLAY", &display_name)
            .env("XAUTHORITY", &authority)
            .env_remove("WAYLAND_DISPLAY")
            .env("WINIT_UNIX_BACKEND", "x11")
            .kill_on_drop(true)
            .spawn()
            .context("Cannot start headless scenario")?;
        let status = tokio::select! {
            status = child.wait() => status?,
            _ = signals.wait() => {
                // Ask the ordinary scenario runner to finalize artifacts and release
                // its sessions. Do not replace its cleanup with a hard kill.
                let pid = child.id().context("Scenario process already exited")?;
                kill(Pid::from_raw(pid as i32), Signal::SIGTERM)?;
                match tokio::time::timeout(Duration::from_secs(35), child.wait()).await {
                    Ok(status) => status?,
                    Err(_) => {
                        child.kill().await?;
                        bail!("Headless scenario did not stop within 35 seconds");
                    }
                }
            }
        };
        ensure!(status.success(), "Headless scenario exited with {status}");
        Ok(())
    })
}
