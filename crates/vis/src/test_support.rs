// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

pub(crate) fn document() -> vmctl_viz_core::Document {
    vmctl_viz_core::Document::new(
        vmctl_viz_core::schema::from_yaml(include_str!("../../../tests/fixtures/editor.yaml"))
            .unwrap(),
        std::path::PathBuf::from("/fixture"),
    )
}
