<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 3. Make draft, saved, applied, and observed state explicit

Status: Complete. Implementation focus: Trust and Developer loop.

## Implementation

The UI keeps this in the existing workspace: comparison state in the stack
button's tooltip, resource labels, and model/runtime values in Properties.
The button shows **Up** when unchanged and **Apply & restart** when there are
changes to apply. Undeployed resource cards show no status.
There is no separate Changes window. Apply & restart validates the current
editor model, saves it to the connected host file, and restarts the stack.
The existing confirmation identifies that file and the restart effect.

The comparison checks the complete model against the host manifest and its
last application. Runtime comparison covers resource presence and explicit
CPU, memory, and network MTU values; other runtime properties and inherited
defaults are not compared. Unknown or stale observations cannot establish a
match. Exporting a copy never clears unapplied changes.
Runtime-only resources are selectable and read-only in the tree and topology,
without inferred connections. Invalid models and concurrent file edits are
rejected before replacing the host file or stopping VMs. Failed operations
remain visible in Activity.

Verified with workspace tests, Clippy, the Wasm build, and the browser
edit → drift → apply/restart → observation fixture.

## Finding

The internal separation of configuration and live state is sound, but the user must reconstruct the relationship among four states:

| State | Meaning |
| --- | --- |
| Draft | The editable document currently depicted by the graph. |
| Saved | The host manifest used by stack operations. |
| Applied | The configuration used by the deployment's previous application. |
| Observed | The resources and properties reported by runtime inventory. |

The deployment may reflect an older application of the saved manifest. Runtime resources can differ from all three configuration states. This distinction matters most when something is wrong.

In the audit fixture, a VM present only in runtime inventory appeared in the terminal picker but disappeared from the resource tree and topology. The tree and live overlay iterate document resources.

The Draft indicator tracks unexported changes. Exporting clears it without deploying those changes, so the indicator cannot establish that the displayed configuration is applied.

## Recommendation

Add a comparison view that identifies resources as declared and present, missing, changed, or present only at runtime. For selected properties, show configured versus observed values where comparison is meaningful.

Distinguish “exported” from “applied.” Before Up, show the exact source and known changes. Where vmctl cannot predict impact, make that uncertainty explicit rather than presenting a precise-looking plan.

## Completion criteria

- [x] Users can tell which configuration the graph depicts and which file an operation will use.
- [x] Resources present only at runtime are available in the resource tree and topology.
- [x] Missing and changed resources can be found without manually comparing YAML and inventory.
- [x] Export status is distinguishable from deployment status.
- [x] Pre-operation review identifies the source, known changes, and limits of impact prediction.

## Evidence

- [Live resource mapping](../crates/vis/src/live.rs).
- [Document-based resource tree](../crates/vis/src/panels.rs).
- [Draft indicator](../crates/vis/src/toolbar.rs).
- [Export baseline tracking](../crates/core/src/document.rs).
- [Fixture showing runtime-only VM in Terminal but not Resources](evidence/health-hover.png).

[Back to audit index](README.md)
