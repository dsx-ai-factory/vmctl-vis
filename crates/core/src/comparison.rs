// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Deliberately narrow comparisons. Omitted values can inherit image or host
//! defaults; they are not evidence of drift. Never include guest environment.
use crate::{Document, ResourceId, ResourceKind};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Compare the complete typed model without sending configuration secrets in
/// inventory responses. Formatting and YAML key order are immaterial.
pub fn revision(config: &crate::schema::StackConfig) -> String {
    profiling::scope!("document.revision");
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(config).expect("stack config serializes"))
    )
}

pub fn properties(doc: &Document, id: &ResourceId) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    match id.kind {
        ResourceKind::Vm => {
            if let Some(vm) = doc.config.vms.get(&id.name) {
                if let Some(cpus) = vm.cpus.filter(|n| *n > 0) {
                    values.insert("CPUs".into(), cpus.to_string());
                }
                if let Some(memory) = vm.memory_mib.filter(|n| *n > 0) {
                    values.insert("Memory (MiB)".into(), memory.to_string());
                }
            }
        }
        ResourceKind::Network => {
            if let Some(mtu) = doc
                .config
                .networks
                .get(&id.name)
                .and_then(|n| n.mtu)
                .filter(|n| *n > 0)
            {
                values.insert("MTU".into(), mtu.to_string());
            }
        }
        _ => {}
    }
    values
}
