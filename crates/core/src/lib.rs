// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Strongly typed stack documents, editing, validation/export and desired topology.
pub mod comparison;
pub mod document;
pub mod manifest;
pub mod mermaid;
pub mod model;
pub mod schema;
pub use document::{Document, ExportJob, ResourceId, ResourceKind};
pub use model::{Edge, EdgeKind, Field, Node, NodeKind, Topology};
pub fn demo() -> anyhow::Result<Document> {
    #[cfg(not(target_arch = "wasm32"))]
    let base = std::env::current_dir()?;
    #[cfg(target_arch = "wasm32")]
    let base = std::path::PathBuf::from("demo");
    Ok(Document::new(
        schema::from_yaml(include_str!("../../../examples/01-first-lan/vm.yaml"))?,
        base,
    ))
}
pub fn document_yaml(config: &schema::StackConfig) -> anyhow::Result<String> {
    profiling::scope!("document.serialize_yaml");
    Ok(serde_yaml_ng::to_string(config)?)
}

#[cfg(test)]
pub(crate) fn test_document() -> Document {
    Document::new(
        schema::from_yaml(include_str!("../../../tests/fixtures/editor.yaml")).unwrap(),
        std::path::PathBuf::from("/fixture"),
    )
}
