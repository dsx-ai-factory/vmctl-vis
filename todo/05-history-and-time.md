<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 5. Add time as a first-class dimension

Status: Open. Implementation focus: Explanation.

## Finding

Observability must answer “what happened?” as well as “what is happening?”

Activity currently displays the latest operation. Jobs live in memory, and external CLI changes appear through refreshed state rather than an event history.

This leaves major questions unanswered: When did this VM stop? Did readiness fail before traffic disappeared? What changed after Up? Was this resource created by the UI or elsewhere?

“Pause log” freezes only the traffic table while animation continues. That behavior is documented, but investigation also needs a way to inspect a consistent moment across views.

## Recommendation

Introduce a bounded event timeline combining operations, observed state transitions, health observations, and capture interruptions. Distinguish an observed transition from a known cause.

Allow users to select a time window, compare before and after, and save an investigation snapshot. Include manifests or their identities, observations, relevant output, timestamps, and coverage.

Provide a clearly labeled way to inspect a consistent moment across views while preserving the distinction between ongoing collection and the displayed historical state.

## Completion criteria

- [ ] More than the latest operation can be reviewed within the retained history.
- [ ] Observed transitions and collection interruptions appear with timestamps.
- [ ] The UI distinguishes known causes from transitions whose cause is unknown.
- [ ] Users can inspect a common time window across relevant views and compare before and after.
- [ ] An investigation snapshot preserves evidence, source identities, and coverage limitations.

## Evidence

- [Latest-operation Activity view](../crates/vis/src/live.rs).
- [In-memory job storage and bounded output](../crates/server/src/lib.rs).
- [Traffic table pause and capture behavior](../crates/vis/src/network.rs).

[Back to audit index](README.md)
