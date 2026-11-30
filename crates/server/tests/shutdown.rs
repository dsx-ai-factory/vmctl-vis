// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

#[cfg(target_os = "linux")]
#[test]
fn standalone_signals_reap_helpers_and_preserve_vm_state() {
    let status = std::process::Command::new("python3")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scripts/check_shutdown.py"
        ))
        .args(["--server", env!("CARGO_BIN_EXE_vmctl-vis-server")])
        .status()
        .expect("run signal integration fixture");
    assert!(status.success());
}
