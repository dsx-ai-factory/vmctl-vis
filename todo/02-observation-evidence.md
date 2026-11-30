<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 2. Expose the evidence already collected

Status: Open. Implementation focus: Trust.

## Finding

Some of the highest-value improvements require better presentation of existing data:

- The API returns observation warnings, but the UI does not display `Snapshot.warnings`.
- It returns manifest status, but the UI does not display `manifest_status`.
- The connection control uses the healthy color whenever the backend is fresh, even when its displayed stack status is “Unknown.”
- Failed VM health can remain buried in hover text while the node prominently says “running.”

The last two behaviors were reproduced with synthetic browser responses. These states make it difficult to distinguish a functioning connection from a functioning system.

The vmctl health observation carries a timestamp, detail, and optional exit code. The adapter reduces it to a status inside a string. A fresh inventory response does not make a cached health check fresh.

## Recommendation

Separate backend connection, observation coverage, VM lifecycle, readiness, and health. A useful summary would say: “2 VMs running · 1 unhealthy · network observation unavailable.”

Preserve observation timestamps and reasons. Present collection failures with enough context to identify the missing evidence and the affected resources. Make manifest status visible as part of the state comparison described in [finding 3](03-state-and-drift.md).

Architecturally, richer structured observations are the prerequisite for richer explanations. Avoid relying on a single state string and a concatenated detail string for independent dimensions of system state.

## Completion criteria

- [ ] Observation warnings and manifest status are visible in the interface.
- [ ] A healthy backend connection cannot make an unknown or unhealthy system appear healthy.
- [ ] Lifecycle, readiness, health, and collection coverage can be inspected independently.
- [ ] Health evidence includes its observation time and available failure detail.
- [ ] Users can distinguish unavailable evidence from a negative observation.

## Evidence

- [API snapshot and resource contract](../crates/api/src/lib.rs).
- [Observation adapter and stack state calculation](../crates/server/src/observe.rs).
- [Connection and stack status control](../crates/vis/src/toolbar.rs).
- [Unknown state without its collection warning](evidence/unknown-warning.png).
- [Failed health beneath running state](evidence/health-hover.png).

[Back to audit index](README.md)
