<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 6. Turn traffic visualization into a diagnostic workflow

Status: Open. Implementation focus: Explanation.

## Finding

The capture implementation provides useful facts: directional flows, endpoint attribution, VXLAN metadata, filtering, and coverage. What is missing is a workflow organized around a question:

> Why can app A not reach service B?

The current metadata cannot establish connection success or failure reliably: TCP flags and connection outcomes are not retained. Those require additional collection and analysis. Animation speed is explicitly unrelated to latency.

An unanimated link can have several meanings: no observed traffic, filtered out, capture unavailable, stale evidence, or ambiguous attribution. Those conditions risk looking similar.

## Recommendation

Help the user establish the source VM, destination address and port, relevant declared attachments, observed traffic in both directions, and gaps in coverage. Then offer the next useful check.

Prioritize conversation summaries, visible numeric rates, short trends, and evidence-linked checks. Keep animation as an optional activity cue.

Expose why a connection has no animation. Preserve the distinction between observed communication and proven reachability. Do not derive connection outcomes or latency from telemetry that does not establish them.

## Completion criteria

- [ ] Users can investigate a specific source, destination, and service port without manually correlating every panel.
- [ ] Relevant traffic in both directions and capture coverage are visible together.
- [ ] Numeric rates and trends support comparison without depending on animation.
- [ ] Missing animation has an inspectable explanation.
- [ ] Connection outcomes or latency are shown only when supported by appropriate evidence.
- [ ] The workflow offers a useful next check while making remaining uncertainty explicit.

## Evidence

- [Packet decoding](../crates/server/src/network/packet.rs).
- [Capture metadata contract](../crates/api/src/lib.rs).
- [Network table, filters, and coverage](../crates/vis/src/network.rs).
- [Traffic animation and rate semantics](../crates/vis/src/graph/traffic.rs).
- [Selected flow details](evidence/flow-selected.png).

[Back to audit index](README.md)
