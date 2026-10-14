//! Strongly typed stack documents, editing, validation/export and desired topology.
pub mod document;
pub mod manifest;
pub mod mermaid;
pub mod model;
pub mod schema;
pub use document::{Document, ExportJob, ResourceId, ResourceKind};
pub use model::{Edge, EdgeKind, Field, Node, NodeKind, Topology};
pub fn demo() -> anyhow::Result<Document> {
    Ok(Document::new(
        schema::from_yaml(include_str!("../../../examples/demo.yaml"))?,
        std::env::current_dir()?,
    ))
}
pub fn document_yaml(config: &schema::StackConfig) -> anyhow::Result<String> {
    Ok(serde_yaml_ng::to_string(config)?)
}
