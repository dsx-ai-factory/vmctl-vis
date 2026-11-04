#![cfg(unix)]
// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use std::{os::unix::fs::PermissionsExt, path::Path, process::Stdio, time::Duration};
use tokio::{io::AsyncBufReadExt, process::Command};

async fn launch(manifest: &Path, vm: &Path, state_home: &Path) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vmctl-vis-server"))
        .arg(manifest)
        .args(["--listen", "127.0.0.1:0", "--vm-bin"])
        .arg(vm)
        .env("XDG_STATE_HOME", state_home)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut output = tokio::io::BufReader::new(child.stdout.take().unwrap()).lines();
    let first_line = tokio::time::timeout(Duration::from_secs(10), output.next_line())
        .await
        .unwrap()
        .unwrap();
    assert!(
        first_line
            .as_deref()
            .is_some_and(|s| s.starts_with("Launcher: ")),
        "backend failed to start: {first_line:?}"
    );
    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(child.id().unwrap() as i32),
        nix::sys::signal::Signal::SIGTERM,
    )
    .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(10), child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
}

#[tokio::test]
async fn moved_manifest_opens_without_reading_or_recreating_a_launcher_registry() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("moved.yaml");
    std::fs::write(&manifest, "version: '0.6'\nname: lab\n").unwrap();
    let vm = dir.path().join("vm");
    std::fs::write(&vm, include_str!("fake_vm.py")).unwrap();
    std::fs::set_permissions(&vm, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.path().join("manifest"), manifest.to_str().unwrap()).unwrap();
    std::fs::write(dir.path().join("state"), "absent").unwrap();

    let state_home = dir.path().join("state home");
    let registry = state_home.join("vmctl-vis/stacks.json");
    std::fs::create_dir_all(registry.parent().unwrap()).unwrap();
    let obsolete = serde_json::json!({"lab": dir.path().join("deleted.yaml")}).to_string();
    std::fs::write(&registry, &obsolete).unwrap();
    launch(&manifest, &vm, &state_home).await;
    assert_eq!(std::fs::read_to_string(&registry).unwrap(), obsolete);

    std::fs::remove_file(&registry).unwrap();
    launch(&manifest, &vm, &state_home).await;
    assert!(!registry.exists());
}
