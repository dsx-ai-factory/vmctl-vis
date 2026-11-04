<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 4. Make selection preserve the investigation

Status: Open. Implementation focus: Investigation.

## Finding

Clicking a VM currently combines several intentions: select it, reveal it, update its properties, and open or resume a shell. The shell action activates Terminal.

The browser audit reproduced the practical consequence: while inspecting captured traffic, selecting a VM replaces the Network panel with Terminal. The evidence disappears just as the user starts investigating it.

Selection can also suppress unrelated traffic animation while Network filters independently control displayed traffic. The effective scope is difficult to understand when those controls are in different panels.

## Recommendation

Selection should update a shared inspection context. Opening a shell should be an explicit action or shortcut. Camera movement should be predictable, with a separate “Reveal” action when needed.

Connect views in both directions. Selecting a flow should highlight its endpoints and relevant attachments. Selecting a resource should offer related flows, events, and dependencies.

Make scope visible. A persistent “Showing app · network lan · live” indicator would explain what the user is seeing and provide one place to clear it.

## Completion criteria

- [ ] Selecting a VM preserves the user's active evidence panel.
- [ ] Shell creation or activation requires an explicit shell action.
- [ ] Selection, camera movement, and view filtering have predictable, distinguishable effects.
- [ ] Flow and resource selections connect the graph with the relevant evidence.
- [ ] Active scope and filters remain visible and can be cleared from a consistent location.

## Evidence

- [Resource and topology selection handlers](../crates/vis/src/panels.rs).
- [Terminal panel activation](../crates/vis/src/live.rs).
- [Traffic suppression on selection](../crates/vis/src/graph/traffic.rs).
- [Capture visible before selection](evidence/capture.png).
- [Capture displaced by selecting a VM](evidence/capture-displaced.png).
- [Selected flow with unchanged graph context](evidence/flow-selected.png).

[Back to audit index](README.md)
