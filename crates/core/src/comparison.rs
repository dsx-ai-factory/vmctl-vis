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
    let digest = Sha256::digest(serde_json::to_vec(config).expect("stack config serializes"));
    digest
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 0x0f])
        .map(|nibble| char::from(b"0123456789abcdef"[usize::from(nibble)]))
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revision_preserves_sha256_wire_format() {
        // SHA-256 of {"version":"0.6","name":"untitled"}. Keep the revision
        // protocol stable across digest crate upgrades, including zero padding.
        assert_eq!(
            revision(&crate::schema::StackConfig::default()),
            "b5f4b9583ba99b998f9af6e1b30fe1a7d0ef9a9e0f5a511812e82176bc7ef76e"
        );
    }
}
