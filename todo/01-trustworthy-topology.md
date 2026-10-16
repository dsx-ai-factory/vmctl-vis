# 1. Make the topology's visual claims trustworthy

Status: Open. Implementation focus: Trust.

## Finding

The layout elects a network's “hub” from its attached machines using total NIC count, with an ID tie-break. It then draws network attachments toward that machine and labels it “Network hub.” A layout heuristic is being presented as a system role.

This was the audit's strongest concern. A developer can reasonably interpret the picture as “traffic passes through this VM,” or “this machine provides the network.” Neither follows from shared network membership. Animated traffic strengthens that interpretation.

## Recommendation

Represent shared L2 membership with an identifiable network segment, bus, or enclosure. Show a VM as a forwarding device when configuration or observation establishes that role. Distinguish inferred grouping from declared physical structure.

Every visible connection should answer: what relationship is this, and what evidence establishes it? Declared attachment, observed communication, dependency, and inferred route need distinct visual meanings.

## Completion criteria

- [ ] Shared network membership does not visually assert an unverified forwarding role for a VM.
- [ ] Layout heuristics are distinguishable from declared or observed system roles.
- [ ] Users can identify each connection's relationship type and supporting evidence.
- [ ] Traffic animation preserves the meaning and limits of the underlying observation.

## Evidence

- [Network hub election and layout](../crates/vis/src/graph/layout.rs).
- [Graph rendering and hub tooltips](../crates/vis/src/graph.rs).
- [Traffic mapping and rendering](../crates/vis/src/graph/traffic.rs).
- [Fixture screenshot showing “Network hub for lan”](evidence/health-hover.png).

[Back to audit index](README.md)
