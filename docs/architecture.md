# Stack editor architecture

The stack document is the source of truth. Both the properties and topology are
projections of the same typed Rust configuration; neither owns a second mutable
copy of resource state.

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

Network focus projects the same topology into an enclosing rectangle containing
only member VMs and labeled NIC ports. Each port retains its edge identity and
can select or focus its network, including other networks. Container bounds
follow the member cards and ports; dragging the header moves the group. The
overview's positions and camera are restored on exit. Selecting a resource
outside the focused member set in the sidebar returns to the overview. Renames
remap layout/focus IDs, and removing the focused network returns to the overview.

The canvas uses different silhouettes/icons for non-network kinds and distinct
directed relationship edges. It stores only layout/selection, not resource configuration.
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
as saved. No deployment command, image resolution, environment-variable lookup,
packet capture, state database access, or polling is involved.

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

Do not add live observation until it has a concrete user workflow. A future
observed-state layer should remain distinct from editable configuration intent.
