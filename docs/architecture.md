<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# Launcher and stack editor architecture

The launcher adds an observed-state layer without changing the editor's YAML
schema or document model:

```text
crates/web (wasm32) -> crates/vis -> crates/api (Serde types only)
                           |
                          HTTP
                           |
                     crates/server -> installed vm CLI -> existing deployment

crates/cli (native) -> starts crates/server + crates/vis
```

The UI has no dependency on the server. The server owns Axum, Tokio process
execution, session manifest registration, and observation. Native and browser
use the same HTTP client and API contract. Only the native composition root links
both UI and backend; the WebAssembly dependency tree excludes the backend.

An optional `crates/scenario` driver is composed by the native CLI when
`--scenario` is supplied. That crate owns configuration, sequencing, assertions,
artifact writing, PNG encoding, and the FFmpeg process. The UI exposes a generic
`automation::Driver` / `automation::Controls` boundary for existing app actions
and observations; it does not depend on the scenario crate. Automated windows
use isolated storage. [Desktop scenarios](scenarios.md) documents the contract,
terminal script protocol, recording lifecycle, and future browser boundary.

The editor joins observations to the loaded manifest using both stack name and
source path. VM names, qualified device/volume names, and network aliases map to
stable editor resource IDs. Live state is a separate overlay on the resource
tree and graph, never a change to YAML or undo history. The editor workspace
opens directly and uses a shared backend connection and snapshot.

The backend watches parent directories of registered and discovered manifests,
filters notifications to their paths, and coalesces save bursts before waking
observation. Watching directories survives atomic file replacement; periodic
observation also recovers from missed events. The watcher belongs to the polling
task and is dropped during shutdown. No filesystem event requests a VM action.
The frontend compares snapshot revisions with its last acknowledged host model
and fetches a changed manifest separately. It accepts only a response matching
the requested revision and current document path. A clean model reloads while
keeping graph layout, selection, and undo history. Local edits instead produce
a reload/keep conflict choice. This host baseline is separate from the export
baseline, so exporting a draft cannot silently authorize replacing it. Invalid
or missing host files retain the last valid editor model and recover on a later
valid revision. Runtime inventory and last-Up status remain independent of this
document synchronization, including when an external agent applies the file.

Individual VM operations re-read inventory, verify stack membership, and pass
the immutable VM ID as an argument to `vm start` or `vm stop`. Individual Down
means stop and preserve storage; stack Down retains its existing teardown
meaning. Resource operations share the stack mutation semaphore and activity
output. Only VM rows expose a lifecycle menu; other resources show status alone.

Terminal sessions live in the server crate (`portable-pty`) and launch only
`vm shell <resolved VM ID>` using vmctl's normal defaults. The CLI owns SSH
credentials and vsock transport. Authenticated HTTP endpoints create sessions,
read output by byte offset, send ordered input/resize messages, and close them.
Buffers are bounded; stale cursors report truncation; sessions expire after ten
idle minutes. There is no fixed terminal-count limit. Closing a session hangs up
the PTY process group and reaps the child. The frontend uses the pure Rust `vt100` parser and an
egui terminal canvas, so native and Wasm share rendering and keyboard behavior.
The editor retains one session/parser per terminal instance. Resource tree and
graph selection inspect the resource without opening or focusing a shell.
**Open terminal** in Properties, or Ctrl/Cmd+Enter with a VM selected, opens or
focuses its shell inside the Terminal panel without replacing other sessions.
The action requires a fresh observation of a running VM. Terminal groups use the same `egui_dock` split tree,
with hidden tab bars and a compact session list. Moving a session between groups
only changes placement, not its parser or HTTP session. Each instance has a stable
terminal focus ID, independent of its VM name or dock
location; only the focused screen consumes input, and every visible screen sizes
its own PTY. Hidden shells and network captures continue polling.
Normal process exits drain remaining output, remove the pane, and release the
backend session. Failures retain output until explicitly relaunched or closed.

Closing a connecting terminal removes its UI immediately but keeps its pending
create receiver until the reply arrives, then closes the returned PTY. Instance
IDs prevent late replies from affecting a newer shell for the same VM.

`workspace.rs` owns a shared `egui_dock::DockState<Panel>` and stable panel IDs.
`panels.rs` dispatches content renderers, which do not allocate screen-edge panels.
Adding a panel means adding its identity/title/menu entry and renderer; docking,
tab grouping, floating windows, resizing, hiding, and maximization are shared.
Layout changes do not create or close SSH sessions. A document/backend change
closes live sessions and clears terminal groups. The versioned saved workspace
layout contains tool panels; terminal sessions and transient maximization are
not persisted. Resetting workspace placement preserves terminal groups and live
sessions. Maximize renders one panel without changing the dock tree, so
restoring recovers the complete arrangement.

Discovery reads the CLI stack catalog and joins its saved source path and stack
ownership with resource inventories. Registering an existing config selects the
same stack ID without running an action. Missing manifests still allow inventory
inspection and name-based teardown. Conflicting manifest paths are reported;
operations recheck the manifest's stack name before invoking vmctl.

Observation runs independently of command jobs. The HTTP API serves cached
snapshots with timestamps, source warnings, and bounded job output. A semaphore
serializes mutations; Restart stops on failure before attempting Up. Subprocesses
use argument vectors, no host shell, null stdin, deadlines, and kill-on-drop
(interactive terminals instead use a PTY with session expiry). Reads
whitelist display fields so resolved guest environment values do not enter the API.

Network capture observes external TAPs and native guest NICs separately. A
native device with an uplink may also deliver packets internally to its guest;
uplink coverage alone does not cover that path. For shared native devices the
backend also observes unicast delivery between host-attachment MACs and native
guest endpoints belonging to the observed PCI function. The guest observer
discovers interfaces across process network namespaces using PCI ancestry,
including SFs moved into containers, and refreshes discovery while capturing.
Interface-local Ethernet addresses distinguish delivery from transit copies and
encapsulated uplink frames. These observations retain their actual direction
and binding; no peer, drop location, or VNI is inferred from topology. Broadcast,
multicast, unknown peer MACs and forwarding that bypasses guest endpoints are
outside this internal capture's coverage. Failure remains explicit and never
falls back to unrelated device/uplink counters.

The local API uses explicit CORS origins. Connection tokens are optional and off
by default. Start the server with `--require-token` to generate a session token
and require bearer authentication; its Launcher URL carries the token in the
fragment. Static assets can be served from the same process. Registered manifest
paths and jobs are session-only; deployed stacks persist in vmctl's own catalog.

The stack document is the source of truth. Both the properties and topology are
projections of the same typed Rust configuration; neither owns a second mutable
copy of resource state.

The topology's **Focus set** popover combines a node checklist and a
case-sensitive name regex (`bmc`, `^bmc$`, or `bmc|ipmi`; `(?i)bmc` ignores
case). Checked nodes and regex matches form one set. **Inverse** focuses its
complement; **Dim others**/**Hide others** then become **Dim selected**/**Hide
selected**. **Inverse** with **Hide selected** replaces the former **Hide
nodes** filter. Hidden nodes, incident connections, and orphaned derived nodes
are removed from the view and diagram exports.

Regex matches follow new and renamed resources. Checklist overrides can add or
remove matches; editing a valid expression resets exclusions. Invalid
expressions retain the last valid match set and layout. Selecting or explicitly
showing a hidden resource adjusts the focus set to reveal it. **Clear** resets
the checklist, expression, and inversion while preserving manual visibility
choices. An empty checklist with no expression leaves the graph unfiltered,
including with **Inverse** enabled; a valid expression matching no nodes still
applies the chosen mode. Opening another document clears the set. These controls
never modify YAML or undo history.

```text
YAML -> strict StackConfig -> Document (transactions, undo/redo)
                                  |             |
                              topology      JSON Schema
                                  |             |
                            wgpu canvas     property form
                                  \             /
                                   typed edits
                                        |
                           path-aware export candidate
                                        |
                           vm stack validate (local)
                                        |
                            atomic new-file YAML export
```

## Schema boundary

`core/schema.rs` mirrors the public YAML wire format, including the custom Go
marshal/unmarshal forms for images, firmware, environment values, and probes.
Enums represent format versions and closed choices; untagged enums represent
scalar/mapping alternatives. Nested objects reject unknown fields. YAML is
first decoded to values and then through JSON into the Rust model to reject
implicit scalar-to-string coercion. The editor never uses untyped flatten maps
to store unspecified resource fields.

`schemars` derives the property schema directly from these definitions. The form
renderer handles references, required/optional fields, enums, unions, primitive
values, lists, and maps. Its JSON values are transient widget state; a changed
form must deserialize to `StackConfig` before it can enter document history.
Default-empty maps/lists stay accessible even when serde omits them from YAML.
`Option<Vec<Nic>>` preserves the special unset-versus-empty distinction.

Rust types enforce structural constraints. vmctl enforces evolving semantic
rules: format availability, durations/CIDRs, OCI references, path requirements,
probe field compatibility, cycles, attachment ownership, and device lifecycle
rules. This deliberately permits incomplete drafts without presenting them as
validated deployable configurations. Unknown fields or unsupported variants
produce import errors, rather than being discarded during export.

Schema updates should compare vmctl's `internal/stack/config.go`, `devices.go`,
`config_yaml.go`, `internal/domain/probe.go`, and the stack specification. Extend
the Rust types and round-trip fixtures together; the form gains the new fields
from the same derivation. Baseline: vmctl commit
`2913a371e6cacdd87382cd9c13180df537da7cf3`, formats 0.1–0.6.

## Document and graph

`Document` groups edits into snapshots with bounded undo/redo history. Resource
rename rewrites typed references in the same transaction. Deletion refuses to
leave explicit local references dangling. The graph coalesces network aliases
by actual name, preserves NIC slots, treats egress as per-VM, and draws missing
references explicitly while editing. Every declaration retains its resource ID
for property selection. Derived nodes navigate to an owning declaration when
one exists; undeclared external references show explanatory inspection text.

The canvas uses a top-to-bottom layout: a compact VM grid ordered by shared
network memberships, supporting resources below their connected machines, then
horizontal L2 network bands. Each NIC uses an independent orthogonal track in
the gaps between card columns, ending in a dot on its network's bus. Multiple
NICs to one network remain distinct. Network headers and borders select the
existing network resource; the band's interior remains available for panning.
External networks have a second outline and an explicit external label.

Power and device bindings form resource groups. A device docks into its host:
it sits flush against the host's right edge, keyed into it by a tab, and the
binding draws no cable. The devices of one host stack top to bottom. Up to
three fit a standard host; more make the host taller, downward, so it keeps its
row. A docked device has no placement of its own and follows its host through
restores and drags. Only a declared device docks: a binding to a missing source
keeps the free card that reports it, joined to its host by a link.

A device bound by several machines is still one card, and no binding needs a
cable. Where those machines stand on one row the card is a bar lying across
their tops: the device's name at its left end and, over each machine, the ports
that machine binds. The bar is keyed into each machine by a tab and its lower
edge is raised between them, so it touches only the machines that bind it and
passes over anything else on the row. Bars over the same machines stack upward.
A device with network cables lies on top, where its top edge is free; below it,
wider bars lie under narrower ones, and a bar reaches down to any of its
machines that no lower bar covers. Group layout stands machines that share a
device side by side, up to six in a row, keeping the machines of the narrowest
device together.

A device shared more widely than that, or by machines on different rows, docks
into the first of them by ID. Its card counts its hosts and names their ports,
every other host carries a tag naming the device and the ports it binds, and a
dashed tie joins the card to those hosts while the device is highlighted. The
tie passes below any taller host standing in its way. Either way the device is
counted, framed, hidden and inspected once, its stored position records its one
card, and that card follows its hosts through restores and drags.

Every cable ending at a docked device gets its own port on the card's free
right edge and its own lane beside the dock. Docks stacked in one column share
the gutter beside it, so lanes are numbered across the column and no two of its
cables run along the same line; a column with more cables than fit at the
standard pitch spaces them closer instead of widening the gutter. A bar's
cables to a leader above it or on its row leave its top edge. Its other cables,
and every cable of a bar lying under another, leave its right end by a lane of
the same column, beside its last machine's dock. A machine under bars keeps its
bottom edge; its upward cables leave its side instead: around the end of the
bars, outside the rack box, where it stands at that end, and otherwise from its
left edge, rising behind the rails of the bars between two machines. No cable
crosses a bar over a machine it stands on. Cables leaving upward take the upper
ports, and the inner lanes of those
starting above them, so cables leaving one way do not cross each other; a cable
turning back into the same dock may cross the others at a right angle. A cable
meets its own cards only at their edge. One rerouted around a card keeps to its
lane beside the docks of its column, unless a card stands in the lane itself,
and a bus cable whose lane is blocked moves to the nearest free channel at its
own offset.

Layout reserves the column beside each host and moves lower rows below a taller
host. A row under bars moves down by their height; bars over a group's first
row move the whole row of groups, so the cards of neighbouring groups stay
level. That room is made when cards are placed, so an edit that gives a host
its first dock, or more devices than a standard host holds, or changes how many
machines share a device, places the overview again. A dock covers its host's right edge: the host's own cables use its other
edges, and supporting links take the first gutter clear of every card they
pass, running under any taller host between their upper end and that gutter.
Links between cards on one row, or on rows with no clear band between them,
pass over the top. A link of a network led by a docked device takes a port and
a lane there like a cable. Resources placed below a taller host, egress
included, start below its whole dock. Rack boxes enclose the lanes their docks can use, identically in both
network layouts. Power-only controllers sit below their targets. Obstructed
management NICs use the outside of the group. Measured traffic on a binding
crosses its joint, above both cards. Joints and device cables are shared by
cable drawing, traffic animation, and exports.

Network focus projects the same topology into an enclosing rectangle containing
only member VMs and labeled NIC ports. Each port retains its edge identity and
can select or focus its network, including other networks. Container bounds
follow the member cards and ports; dragging the header moves the group. The
overview's positions and camera are restored on exit. Selecting a resource
outside the focused member set in the sidebar returns to the overview. Renames
remap layout/focus IDs, and removing the focused network returns to the overview.

The canvas uses different silhouettes/icons for non-network kinds and distinct
directed relationship edges. It stores only layout/selection, not resource configuration.
Selected NIC routes show network and NIC labels outside cards and other labels;
the focused network view retains its existing labeled ports. Narrow property
panels place scalar labels above their editors, and layout controls wrap as groups.
The header reports backend connection health separately from stack runtime state;
stale observations never display a healthy runtime color.
It uses egui geometry through eframe's forced wgpu renderer; a custom GPU pipeline
is unnecessary for this prototype's graph sizes. Node positions survive edits
within a session. Layout resets the active view; adding resources preserves
existing positions. Dragging never edits attachments or document history. Host
interfaces and device package contents are not probed.

## File operations

Import reads the original YAML, rather than vmctl's normalized output, to retain
omitted defaults and relative paths. The source file is never overwritten.
Export rebases relative file paths if needed and materializes an implicit stack
name to preserve its meaning outside the source directory. It writes a temporary
file in the output directory, validates that exact candidate, and commits with
`persist_noclobber` only on success. Temporary files are cleaned on failure.

The validator runs in a worker thread with an asynchronous subprocess deadline
and kill-on-drop. Editing stays responsive while it runs. Results retain their
revision, so validating or exporting an older snapshot cannot mark later edits
as saved. The editor's validation/export path performs no deployment. Launcher
observation and actions live in the separate server crate.

Diagram exports are separate from validated YAML exports. Mermaid is a pure
projection of the complete core topology with generated node IDs and escaped
labels. SVG/PNG capture the graph's existing egui vector primitives in an isolated
headless context, using a cloned layout and the active network focus. The export
camera fits the whole drawing, including routed edges; selection and grid are
omitted. SVG serialization retains clipping, shapes, and positioned glyphs.
`usvg` outlines text using egui's bundled fonts; `resvg` rasterizes the same
drawing to PNG without a display/GPU or external renderer. GUI exports run on a
worker thread, commit with `persist_noclobber`, and never mark a draft as saved.

## Browser target

`crates/web` starts an eframe `WebRunner` on an HTML canvas. Trunk compiles only
this entry point for `wasm32-unknown-unknown`, bundles the matching wasm-bindgen
loader and its JavaScript snippets, and emits a static `dist/` website. The
browser enables eframe's glow/WebGL backend; native retains wgpu. Neither a
backend nor an npm build participates in file loading or rendering.

The document model, schema, property forms, canvas, and in-memory diagram
renderers are shared. Native-only dependency sections exclude Tokio and tempfile
from Wasm. Native process/file APIs are compiled only for native targets. Browser
imports use `Document::from_upload` and egui's asynchronous dropped-file API or a
file picker. Input is size-limited, decoded as UTF-8, and parsed strictly before
replacing the active document. Dirty replacements require an explicit choice.

Diagram rendering now returns bytes before its platform-specific save step.
Native saves retain atomic no-clobber semantics; browser saves use Blob URLs and
download anchors, with delayed URL revocation. YAML downloads serialize the
typed config directly, preserving relative paths and omitted names. They are
drafts with no vmctl semantic validation. A download request marks that revision
exported; browsers cannot confirm whether the user completed the disk save.
JSON/Mermaid describe the complete topology; SVG/PNG capture the current graph
view. File parsing and diagram rendering run on the browser UI thread, so large
PNG exports can briefly pause interaction. Document edits stay in memory; a
before-unload handler warns while changes remain unexported.

## Next iterations

- Field-level semantic diagnostics instead of a single vmctl validation message.
- Schema change detection against a versioned upstream schema, if vmctl exposes one.
- Searchable sectioned VM properties, richer resource reference navigation, and
  graphical attachment editing.
- Persisted layouts, document tabs, and optional comment-preserving YAML edits.
- Coalesce rapid property edits into larger undo units; current history records
  individual edited frames and is capped at 100 snapshots.

Observed state remains separate from editable configuration intent. Follow-ups
include a versioned machine-readable stack/network CLI contract, durable job
history, richer live topology overlays, and remote service packaging.
