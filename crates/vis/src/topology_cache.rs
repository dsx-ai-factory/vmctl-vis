// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Document fields are public, including in editor and scenario code. Exact
//! snapshots keep projection reuse correct for direct edits, undo, and reloads.
use std::{path::PathBuf, sync::Arc};
use vmctl_vis_core::{Document, Topology, manifest, schema::StackConfig};

#[derive(Default)]
pub(super) struct TopologyCache {
    saved: Option<(StackConfig, Option<PathBuf>, PathBuf, Arc<Topology>)>,
    yaml: Option<Arc<crate::yaml_preview::YamlPreview>>,
}

impl TopologyCache {
    pub fn get(&mut self, doc: &Document) -> Arc<Topology> {
        profiling::scope!("manifest.topology.cached");
        let unchanged = self
            .saved
            .as_ref()
            .is_some_and(|(config, source, base, _)| {
                config == &doc.config && source == &doc.source && base == &doc.base
            });
        if !unchanged {
            self.yaml = None;
            profiling::scope!("manifest.topology.rebuild");
            self.saved = Some((
                doc.config.clone(),
                doc.source.clone(),
                doc.base.clone(),
                Arc::new(manifest::topology(doc)),
            ));
        }
        // UI edits replace this pass's Arc; runtime augmentation uses make_mut.
        // Camera-only frames share the desired projection without a deep copy.
        Arc::clone(&self.saved.as_ref().unwrap().3)
    }

    pub fn yaml(&mut self, doc: &Document) -> Arc<crate::yaml_preview::YamlPreview> {
        // The same exact snapshot observes direct edits, undo, and reloads.
        self.get(doc);
        Arc::clone(self.yaml.get_or_insert_with(|| {
            profiling::scope!("editor.yaml_serialize");
            Arc::new(crate::yaml_preview::YamlPreview::new(
                vmctl_vis_core::document_yaml(&doc.config).unwrap_or_default(),
            ))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_tracks_direct_edits_and_paths_without_retaining_runtime_nodes() {
        let mut doc = Document::new(
            vmctl_vis_core::schema::from_yaml(
                "version: '0.6'\nname: lab\nvms:\n  host:\n    image: test\n    cpus: 1\n",
            )
            .unwrap(),
            "/first".into(),
        );
        let mut cache = TopologyCache::default();
        let first_yaml = cache.yaml(&doc);
        assert!(Arc::ptr_eq(&first_yaml, &cache.yaml(&doc)));
        let mut first = cache.get(&doc);
        assert!(Arc::ptr_eq(&first, &cache.get(&doc)));
        Arc::make_mut(&mut first).nodes.clear();
        assert_eq!(*cache.get(&doc), manifest::topology(&doc));
        doc.config.vms.get_mut("host").unwrap().cpus = Some(8);
        assert_eq!(*cache.get(&doc), manifest::topology(&doc));
        assert!(!Arc::ptr_eq(&first_yaml, &cache.yaml(&doc)));
        let edited_yaml = cache.yaml(&doc);
        assert!(Arc::ptr_eq(&edited_yaml, &cache.yaml(&doc)));
        doc.source = Some("/other/stack.yaml".into());
        doc.base = "/other".into();
        assert_eq!(*cache.get(&doc), manifest::topology(&doc));
        doc.config.vms.get_mut("host").unwrap().cpus = Some(1);
        assert_eq!(*cache.get(&doc), manifest::topology(&doc));
    }
}
