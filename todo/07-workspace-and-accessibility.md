<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 7. Improve workspace hierarchy and accessibility

Status: Open. Implementation focus: Investigation.

## Finding

In the default layout, topology receives roughly a third of the window area. An almost empty Properties panel and idle Activity panel occupy substantial space. The large topology fits, but labels and connection details become difficult to read.

Docking is useful customization, but users should not have to arrange their workspace before they can understand their system.

The browser accessibility-tree check exposed another gap: application controls and resource nodes were absent; only the canvas and an input were exposed. This finding describes the inspected browser build, not a comprehensive assistive-technology audit of every platform.

## Recommendation

Provide useful starting arrangements for Overview, Investigate, and Edit, preserving the current stack and selection. Collapse idle panels. Make the resource inspector begin with runtime facts, problems, and relationships; put configuration editing behind a deliberate choice.

At different zoom levels, change the information shown: group summaries at overview scale, resources at intermediate scale, and interfaces and measurements up close. Shrinking every label produces a smaller diagram, not a useful overview.

Make keyboard resource navigation, accessible labels, non-color status cues, and reduced motion part of the core interaction design.

## Completion criteria

- [ ] Default arrangements support overview, investigation, and editing without requiring manual docking first.
- [ ] Idle panels do not unnecessarily constrain the topology.
- [ ] The inspector prioritizes runtime facts and relevant problems during investigation.
- [ ] Overview-scale information remains useful and readable through aggregation and progressive detail.
- [ ] Browser controls and resource information are exposed to accessibility tooling.
- [ ] Resource navigation works with the keyboard, status does not depend solely on color, and motion can be reduced.

## Evidence

- [Workspace defaults and docking](../crates/vis/src/workspace.rs).
- [Properties and inspection rendering](../crates/vis/src/lib.rs).
- [Graph text and zoom handling](../crates/vis/src/graph.rs).
- [Browser canvas](../web/index.html).
- [Current large-topology default layout](evidence/large-default.png).

[Back to audit index](README.md)
