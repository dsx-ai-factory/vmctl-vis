// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use serde::{Serialize, de::DeserializeOwned};
use vmctl_vis_api::{Action, JobState, ManifestStatus, Resource, ResourceKind};

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(cases: &[(T, &str)]) {
    for (value, wire) in cases {
        let json = serde_json::json!(wire);
        assert_eq!(serde_json::to_value(value).unwrap(), json);
        assert_eq!(&serde_json::from_value::<T>(json).unwrap(), value);
    }
}

#[test]
fn typed_states_preserve_the_existing_wire_contract() {
    round_trip(&[
        (ResourceKind::Vm, "VM"),
        (ResourceKind::Network, "Network"),
        (ResourceKind::Device, "Device"),
        (ResourceKind::Volume, "Volume"),
        (ResourceKind::Image, "Image"),
    ]);
    round_trip(&[
        (JobState::Running, "running"),
        (JobState::Succeeded, "succeeded"),
        (JobState::Failed, "failed"),
        (JobState::Interrupted, "interrupted"),
    ]);
    round_trip(&[
        (ManifestStatus::Current, "current"),
        (ManifestStatus::Changed, "changed"),
        (ManifestStatus::Missing, "missing"),
        (ManifestStatus::Unavailable, "unavailable"),
        (ManifestStatus::Unregistered, "unregistered"),
        (ManifestStatus::Deleting, "deleting"),
        (ManifestStatus::NotApplied, "not applied"),
        (ManifestStatus::Unknown, "unknown"),
    ]);
    assert!(!JobState::Running.is_finished());
    for state in [JobState::Succeeded, JobState::Failed, JobState::Interrupted] {
        assert!(state.is_finished());
    }
}

#[test]
fn unknown_manifest_status_is_conservative_but_invalid_owned_types_are_rejected() {
    assert_eq!(
        serde_json::from_str::<ManifestStatus>("\"future status\"").unwrap(),
        ManifestStatus::Unknown
    );
    assert!(serde_json::from_str::<JobState>("\"runing\"").is_err());
    assert!(serde_json::from_str::<ResourceKind>("\"vm\"").is_err());
}

#[test]
fn only_vms_in_supported_runtime_states_offer_actions() {
    for kind in [
        ResourceKind::Vm,
        ResourceKind::Device,
        ResourceKind::Volume,
        ResourceKind::Network,
        ResourceKind::Image,
    ] {
        for state in ["running", "stopped", "absent", "unknown", "future state"] {
            let resource = Resource {
                kind,
                name: "resource".into(),
                state: state.into(),
                detail: String::new(),
                declared: true,
                observed: None,
            };
            assert_eq!(
                resource.has_terminal(),
                kind == ResourceKind::Vm && state == "running"
            );
            for action in [Action::Up, Action::Stop, Action::Down, Action::Restart] {
                let supported = kind == ResourceKind::Vm
                    && matches!(
                        (state, action),
                        ("running", Action::Down | Action::Stop | Action::Restart)
                            | ("stopped", Action::Up | Action::Restart)
                    );
                assert_eq!(resource.supports(action), supported);
            }
        }
    }
}
