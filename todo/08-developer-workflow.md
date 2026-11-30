<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 8. Complete the developer's edit–validate–apply–verify loop

Status: Open. Implementation focus: Developer loop.

## Finding

Typed forms cover a lot of configuration, but field coverage is only part of developer functionality.

The missing connections are field-level semantic diagnostics, navigation between a resource and its YAML, explanations of effective defaults, and a clear handoff from an edited revision to deployment and verification. Browser YAML is currently a read-only preview, and semantic validation is unavailable there.

Action terminology also needs consistency. VM Down stops a VM and preserves its disk; stack Down deletes VMs and their disks. Confirmation text helps, but the labels should communicate those effects directly.

## Recommendation

Support a continuous developer workflow:

> This value is invalid → this resource is affected → here is the relevant configuration → here is what changed → here is the resulting observation.

Connect field-level diagnostics to the responsible resource and configuration. Explain effective defaults and the source of those values. Make the revision being validated, applied, and verified explicit, building on [finding 3](03-state-and-drift.md).

Use action names that communicate their effect, such as Stop VM and Delete stack resources, rather than giving Down different meanings at different scopes.

## Completion criteria

- [ ] Semantic diagnostics navigate to the responsible resource and field where that information is available.
- [ ] Users can move between a resource and its corresponding YAML.
- [ ] Effective defaults and their sources can be understood without guessing.
- [ ] A specific revision can be followed through validation, application, and observed results.
- [ ] Browser users have a clear semantic-validation workflow.
- [ ] Lifecycle action labels communicate the actual effect and persistence consequences consistently.

## Evidence

- [Schema-driven property forms](../crates/vis/src/properties.rs).
- [Read-only YAML preview](../crates/vis/src/panels.rs).
- [Platform-specific validation entry point](../crates/vis/src/toolbar.rs).
- [VM and stack action semantics](../crates/vis/src/live.rs).
- [Document validation and export](../crates/core/src/document.rs).

[Back to audit index](README.md)
