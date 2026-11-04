#![cfg(not(target_arch = "wasm32"))]
// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use vmctl_vis_core::Document;

#[test]
fn manifest_file_reads_reject_oversized_documents() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("large.yaml");
    let mut yaml = b"version: '0.6'\n#".to_vec();
    yaml.resize(16 * 1024 * 1024 + 1, b' ');
    std::fs::write(&path, yaml).unwrap();
    let error = Document::load(&path)
        .err()
        .expect("oversized manifest accepted");
    assert_eq!(error.to_string(), "manifest exceeds 16 MiB");
}

#[test]
#[cfg(unix)]
fn manifest_file_reads_reject_devices() {
    let error = Document::load(std::path::Path::new("/dev/null"))
        .err()
        .expect("device accepted");
    assert_eq!(error.to_string(), "manifest must be a regular file");
}

#[test]
fn manifest_file_reads_accept_the_limit_and_resolve_symlinks() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("manifest.yaml");
    let mut yaml = b"version: '0.6'\nname: bounded\n#".to_vec();
    yaml.resize(16 * 1024 * 1024, b' ');
    std::fs::write(&path, &yaml).unwrap();
    let doc = Document::load(&path).unwrap();
    assert_eq!(doc.name(), "bounded");
    assert_eq!(doc.source, Some(path.canonicalize().unwrap()));
    #[cfg(unix)]
    {
        let link = directory.path().join("link.yaml");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert_eq!(Document::load(&link).unwrap().source, doc.source);
    }
}

#[test]
#[cfg(unix)]
fn manifest_file_reads_reject_fifos_without_waiting_for_a_writer() {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("pipe.yaml");
    let c_path = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: c_path is a live, NUL-terminated path within this test's directory.
    assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
    let error = Document::load(&path).err().expect("FIFO accepted");
    assert_eq!(error.to_string(), "manifest must be a regular file");
}
