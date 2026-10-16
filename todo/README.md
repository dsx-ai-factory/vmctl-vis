# Developer functionality and observability audit

Audit date: 2026-10-16. All findings are open recommendations; this directory does not record implementation work.

## Assessment

The tool has a strong foundation, but it currently helps users manipulate and watch a system more than it helps them explain that system. The biggest opportunity is connecting configuration, observations, changes, and evidence into a coherent investigation. Several interactions currently interrupt that investigation.

The foundations worth preserving are substantial: configuration and observations are separated internally; network capture exposes coverage; terminals maintain sessions; network focus reduces complexity; typed editing protects references; and diagram export supports communicating what users learn.

The product recommendation is to make the resource inspector and investigation workflow the center of the experience, with topology providing spatial context. A developer should be able to select something and understand its state, relationships, recent changes, and unanswered questions without losing their place.

## Findings

The findings are ordered by audit priority. The implementation sequence below groups overlapping work across findings.

| # | Finding | Status |
| --- | --- | --- |
| 1 | [Make the topology's visual claims trustworthy](01-trustworthy-topology.md) | Open |
| 2 | [Expose the evidence already collected](02-observation-evidence.md) | Open |
| 3 | [Make draft, saved, applied, and observed state explicit](03-state-and-drift.md) | Open |
| 4 | [Make selection preserve the investigation](04-selection-and-context.md) | Open |
| 5 | [Add time as a first-class dimension](05-history-and-time.md) | Open |
| 6 | [Turn traffic visualization into a diagnostic workflow](06-network-diagnostics.md) | Open |
| 7 | [Improve workspace hierarchy and accessibility](07-workspace-and-accessibility.md) | Open |
| 8 | [Complete the developer's edit–validate–apply–verify loop](08-developer-workflow.md) | Open |

## Suggested implementation sequence

| Order | Focus | Completion criterion |
| --- | --- | --- |
| First | Trust | No inferred forwarding roles; warnings, health age, drift, and runtime-only resources are visible. |
| Second | Investigation | Selection preserves the active task; graph, inspector, flows, and events share context. |
| Third | Explanation | A timeline and focused network workflow explain changes and expose remaining uncertainty. |
| Fourth | Developer loop | A specific configuration revision can be inspected, validated, applied, and checked against observations. |

## Evaluation

Evaluate progress with realistic tasks:

- Diagnose a running-but-unhealthy VM.
- Find an unexpected runtime resource.
- Explain a failed connection.
- Determine what changed after deployment.

Measure time to the correct explanation, navigation required, and whether users can identify the evidence supporting their conclusion.

## Audit scope and evidence

The audit reviewed the current working tree, built the browser application, and exercised small and large topologies plus synthetic live responses. It made no source changes or real VM operations. Runtime checks concern interface behavior, not actual guest health or network performance.

Screenshots in [evidence/](evidence/) preserve selected browser observations. Health failures, collection warnings, runtime-only resources, and capture data shown in those screenshots were supplied by an isolated fixture. They are not reports about the host's real VMs.

Source links identify implementation examined during the audit. Findings describe the working tree at the audit date, including existing uncommitted work; they should be rechecked against later changes before implementation.
