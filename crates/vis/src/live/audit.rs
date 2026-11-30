// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;

/// Synthetic observations only; this test never opens a backend connection.
#[test]
#[ignore = "local resource inventory performance audit"]
fn profile_inventory_mapping() {
    let folder = std::path::PathBuf::from(std::env::var("VMCTL_VIS_PROFILE_FIXTURES").unwrap());
    for pairs in [100, 350, 700] {
        let doc = Document::load(&folder.join(format!("vm-{pairs}.yaml"))).unwrap();
        let mut stack = Stack {
            id: "audit".into(),
            name: doc.name(),
            path: None,
            discovered: true,
            manifest_status: vmctl_vis_api::ManifestStatus::Current,
            manifest_error: None,
            revision: None,
            state: "running".into(),
            resources: Vec::new(),
            job: None,
        };
        stack.resources = map_resources(&doc, &stack, true)
            .into_values()
            .map(|live| {
                let mut resource = live.resource;
                resource.observed = Some(BTreeMap::new());
                resource
            })
            .collect();
        for index in 0..pairs {
            stack.resources.push(Resource {
                kind: ApiResourceKind::Vm,
                name: format!("extra-{index}"),
                state: "running".into(),
                detail: String::new(),
                declared: false,
                observed: Some(BTreeMap::new()),
            });
        }
        let expected = doc.resources().len() + pairs;
        let start = std::time::Instant::now();
        for _ in 0..5 {
            let mapped = map_resources(&doc, &stack, true);
            assert_eq!(mapped.len(), expected);
            std::hint::black_box(mapped);
        }
        eprintln!(
            "inventory {pairs}: {:.3} ms",
            start.elapsed().as_secs_f64() * 200.
        );
        let resources = map_resources(&doc, &stack, true);
        let desired = std::sync::Arc::new(vmctl_vis_core::manifest::topology(&doc));
        let start = std::time::Instant::now();
        for _ in 0..5 {
            let mut observed = std::sync::Arc::clone(&desired);
            crate::drift::augment_topology(&mut observed, &resources);
            assert_eq!(observed.nodes.len(), desired.nodes.len() + pairs);
            std::hint::black_box(observed);
        }
        eprintln!(
            "runtime-extra {pairs}: {:.3} ms",
            start.elapsed().as_secs_f64() * 200.
        );
    }
}
