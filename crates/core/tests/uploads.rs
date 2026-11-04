// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use vmctl_viz_core::{Document, document_yaml, manifest, schema};

#[test]
fn upload_round_trips_config_and_relative_paths_without_a_filesystem() {
    let yaml = include_bytes!("fixtures/complete.yaml");
    let doc = Document::from_upload("C:\\fakepath\\lab.YML", yaml).unwrap();
    assert_eq!(doc.source.as_deref().unwrap().to_str(), Some("lab.YML"));
    assert!(!doc.dirty());
    assert!(!doc.can_undo());
    let expected = schema::from_yaml(std::str::from_utf8(yaml).unwrap()).unwrap();
    assert_eq!(doc.config, expected);
    assert_eq!(
        schema::from_yaml(&document_yaml(&doc.config).unwrap()).unwrap(),
        expected
    );
    manifest::topology(&doc).validate().unwrap();
}

#[test]
fn upload_accepts_bom_and_uses_filename_only_as_a_display_fallback() {
    let doc = Document::from_upload(
        "/not/a/real/directory/lab.yaml",
        "\u{feff}version: '0.6'\n".as_bytes(),
    )
    .unwrap();
    assert_eq!(doc.name(), "lab");
    assert_eq!(doc.config.name, None);
    assert!(!document_yaml(&doc.config).unwrap().contains("name:"));
}

#[test]
fn upload_rejects_unsupported_files_without_silently_dropping_fields() {
    for (name, bytes) in [
        ("stack.txt", b"version: '0.6'".as_slice()),
        ("stack.yaml", b"vms: [".as_slice()),
        ("stack.yaml", b"unknown: true".as_slice()),
        ("stack.yml", &[0xff, 0xfe]),
    ] {
        assert!(
            Document::from_upload(name, bytes).is_err(),
            "accepted {name}"
        );
    }
    assert!(Document::from_upload("large.yaml", &vec![b' '; 16 * 1024 * 1024 + 1]).is_err());
}
