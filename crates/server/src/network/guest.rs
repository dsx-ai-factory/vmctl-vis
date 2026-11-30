// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Native bindings have no host TAP. Read packet prefixes inside the guest over
//! vmctl's vsock SSH transport, which does not traverse the observed NIC.
use super::*;
use tokio::io::AsyncWriteExt;

pub(super) fn command(config: &Config, target: &Target) -> Command {
    let owner = target.attachment.as_ref().unwrap();
    let selector = target.peer_capture.as_ref().map_or_else(
        || owner.mac.clone(),
        |peer| serde_json::to_string(peer).expect("serializable capture selector"),
    );
    let mut command = Command::new(&config.vm_bin);
    command
        .args([
            "shell",
            &owner.vm,
            "--",
            "sudo",
            "-n",
            "python3",
            "-u",
            "-c",
            include_str!("guest_capture.py"),
            &selector,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    command
}

pub(super) async fn heartbeat(mut stdin: Option<tokio::process::ChildStdin>) -> Result<()> {
    let Some(stdin) = stdin.as_mut() else {
        return std::future::pending().await;
    };
    loop {
        stdin.write_all(b"1\n").await?;
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
