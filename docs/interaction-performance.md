<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# Large-stack interaction performance audit

The local scale audit uses 100, 350, and 700 machine/DPU pairs. Each pair includes
its associated BMCs, devices, and networks, so the resulting graphs have
`11 × pairs + 15` nodes and `26 × pairs + 18` edges. The 700-pair document contains
7,715 nodes and 18,218 edges. Fixtures retain the original stack's shared networks
and top-of-rack switches; Tor1 has `2 × pairs + 3` NIC entries.

## Reproduce the browser audit

Build a release web distribution, then run the real canvas UI in an isolated
browser for each case:

```sh
trunk build --release --features profile --dist artifacts/interaction-site
uv run scripts/profile_interactions.py /path/to/vm-700.yaml \
  --dist artifacts/interaction-site --out artifacts/interaction-results \
  --steps 20 --deadline 60
```

The default uses installed Google Chrome and the desktop display, at 1500×960,
DPR 1. `--browser` selects another Chromium executable; `--headless` selects
headless rendering. Compare like renderer, viewport, fixture, and step count.
Use `--cases navigation,focus-regex` to select a subset. No browser context,
selection, saved document, or layout state carries across cases.

The browser request gate permits only static GET requests to the ephemeral local
server, and rejects any backend or external request. The harness never invokes
Up, deployment, terminals, lifecycle operations, or a backend. Each case exports
its initial and final topology and requires exact equality. The edit case also
checks the edited name, undo, redo, and final restoration through actual exported
JSON. A per-case parent watchdog terminates only its owned worker process group;
it preserves progress when the editor fails to respond.

The fixture-specific controls use fixed viewport coordinates. Pilot screenshots
must confirm the intended operation after UI changes: a matching focus regex and
an invalid regex error, two selected cards, an open reference dropdown, actual
column reflow, and Tor1 with its NIC section expanded. A successful topology
invariant alone does not prove that a coordinate hit the intended control.

## Coverage and evidence

| Case family | Operations |
| --- | --- |
| Navigation | Fit, wheel zoom, verified-background camera pan, selected pan |
| Resources | Forward/back scroll, section resource visibility, section connection visibility |
| Properties | Select DPU, forward/back scroll, property filter, network reference dropdown and scroll |
| Large property form | Select Tor1, open all NIC entries, forward/back scroll |
| Editing | Stack-name edit, undo, redo, restore; exported values checked |
| Focus | Plain highlight, checklist open/scroll, valid/invalid/recovered regex, dim/isolate, inverse, two-card selection |
| Geometry | Card/group drag, viewport resize, dock resize, 1/6/12/3 group columns |
| Routing | Network buses, all networks, dependency links, bus layout combined with VM or network-only regex isolation |
| YAML | Open preview, scroll, repeated redraw |

Each case saves before/after screenshots and topology, action progress,
`frames.json`, `cpu.cpuprofile`, and `summary.json`. Phase summaries separate
interaction wall time from actual rendered animation callback duration and
animation cadence. Wall time includes test-driver round trips and deliberate
waits; it is not application CPU time. Callback duration includes the application's
frame work and graphics submission, but is not GPU completion time or FPS. CDP
sampling is enabled consistently in both versions. Input handlers can perform substantial synchronous work outside animation
callbacks: section visibility and bus layout changes therefore need both the
interaction wall duration and the sampled CPU profile. Cold mutations and steady
redraws are reported separately; small samples should not be interpreted as stable
latency percentiles.

For causal Rust scopes, repeat selected cases with `--profile`. This requires a
profile-enabled web build and saves `rust-scopes.json` plus `rust-trace.json` for
Perfetto/Chrome. During a phase, the bounded collector is drained every 25 ms and
retains named application scopes, excluding egui's per-widget scopes. Empty or
overflowed captures fail explicitly. These instrumented timings must be kept
separate from the normal timing sweep.

The instrumented run also records `bufferData`/`bufferSubData` call duration and
byte counts in `gl-calls.json`, with summed upload-call duration per rendered
frame. This measures time spent inside those API calls, which may include driver
blocking; it does not measure GPU completion. It helps distinguish dense geometry
submission from repeated application-side lookup work.

The inverse/Hide attribution sample retained 355 application scopes across five
steady UI passes with no dropped entries. Median instrumented costs were 49.6 ms
for the UI, 25.8 ms for edges, 4.5 ms for cards, and 0.3 ms for cached scene access;
upload API calls consumed 18.3 ms per rendered frame. Instrumentation raised the
callback median to 149 ms versus approximately 88 ms in the normal sweep, so these
scope timings explain cost distribution and are not a substitute for normal
frame timings. The sample predates the final static layout fixes, which do not
change the steady rendering path.

Deterministic Rust interaction benchmarks supplement coordinate-driven browser
coverage for shared-network focus, large selection sets, traffic overlays, group
moves, and routing. Native Tracy captures measure the same instrumented code
paths with the desktop renderer; see [graph-performance.md](graph-performance.md)
for capture commands and the first optimization pass.

## Baseline provenance

The interaction audit baseline is checkpoint `ac506ad`, after the first
700-pair navigation optimization. Frozen artifacts and SHA-256 hashes are in
`artifacts/interaction-audit/baseline/snapshot.json`; this baseline is distinct
from the original pre-optimization `before-700.tracy` trace. Generated fixtures
and validation reports are under `artifacts/interaction-audit/fixtures/`.

Timing runs are serialized with other benchmark and compilation activity on the
host. Failed or timed-out cases retain their status and last attempted phase;
they are never replaced by a synthetic time or reported as a passing interaction.

## Measured baseline

On the desktop NVIDIA RTX 6000 Ada renderer, eight-step sweeps exposed costs that
navigation alone did not exercise. These values are from the frozen baseline,
with Rust scope collection disabled:

| Operation | 100 pairs | 350 pairs | 700 pairs |
| --- | ---: | ---: | ---: |
| Expanded Tor1 NIC scroll, median callback | 19.1 ms | 87.4 ms | 243.1 ms |
| Inverse focus with other nodes hidden, median callback | 19.8 ms | 124.6 ms | 494.0 ms |
| YAML preview steady redraw, median callback | 10.9 ms | 41.0 ms | 76.8 ms |
| Card drag, slowest observed callback | 38.9 ms | 259.7 ms | 874.1 ms |
| Show all network buses, action wall time | 0.18 s | 1.18 s | 4.51 s |
| Hide all VMs, action wall time | 0.40 s | 13.10 s | Timed out |

The last timeout is a 30-second whole-case watchdog, reached while the hide action
was still running; it is not a measured 30-second action duration. All 26 cases
completed at 100 and 350 pairs, including the two supplemental combined routing
cases. At 700 pairs, 25 completed and the visibility case timed out. One initial
JSON-download harness timeout occurred before the
properties-scroll phase; its isolated rerun passed and both artifacts were kept.
The 100-pair group-drag and corrected resize-event samples are supplemental runs.

`artifacts/interaction-audit/comparison.json` combines every case and phase,
including these supplemental/retry paths and failure statuses. Raw browser
profiles use numeric WebAssembly function names in this optimized distribution;
use the Rust scope collector or native Tracy for named causal attribution.

## Final browser results

All 78 final cases passed: 26 interactions at each of 100, 350, and 700 pairs,
with exact topology preservation, no page errors, and no backend or external
requests. This includes
network-only bus isolation with 2,101 visible resources and zero connections.
The final binary and web hashes are recorded in
`artifacts/interaction-audit/final/snapshot.json`.

| 700-pair operation | Baseline | Final |
| --- | ---: | ---: |
| Expanded Tor NIC scroll, median callback | 243.1 ms | 38.7 ms |
| Isolated focus, median steady callback | 145.9 ms | 13.9 ms |
| Inverse/Hide focus, median steady callback | 494.0 ms | 93.9 ms |
| YAML preview, median steady callback | 76.8 ms | 14.6 ms |
| Card drag, slowest observed callback | 874.1 ms | 251.1 ms |
| Group drag, slowest observed callback | 852.5 ms | 256.2 ms |
| Show all network buses, action wall time | 4.51 s | 0.50 s |
| Hide all VMs, action wall time | Case watchdog timeout | 0.264 s |
| Network-only bus isolation, action wall time | 9.856 s | 0.200 s |
| Network-only bus isolation, median steady callback | 186.1 ms | 24.0 ms |

The drag maxima include cold geometry changes, while median steady callbacks
measure repeated rendering. The inverse view still draws nearly the entire
graph; its remaining cost is visible in both geometry scopes and WebGL upload
calls. These results are improvements in specific tested interactions, not a
claim of 60 FPS throughout the editor.

Final scaling for the same workloads and eight driver steps:

| Operation | 100 pairs | 350 pairs | 700 pairs |
| --- | ---: | ---: | ---: |
| Expanded Tor NIC scroll, median callback | 5.9 ms | 16.3 ms | 38.7 ms |
| Inverse/Hide focus, median steady callback | 15.5 ms | 39.8 ms | 93.9 ms |
| YAML preview, median steady callback | 2.5 ms | 4.9 ms | 14.6 ms |
| Card drag, slowest observed callback | 32.1 ms | 108.2 ms | 251.1 ms |
| Show all network buses, action wall time | 0.127 s | 0.235 s | 0.499 s |
| Hide all VMs, action wall time | 0.080 s | 0.167 s | 0.264 s |
| Network-only bus isolation, action wall time | 0.081 s | 0.164 s | 0.200 s |

## Isolated native work

Release CPU probes separate model/layout work from browser input handling and
rendering. At 700 pairs:

| Layout operation | Baseline | Optimized |
| --- | ---: | ---: |
| Initial geometry | 425.9 ms | 102.8 ms |
| Group drag geometry | 259.2 ms | 90.6 ms |
| Network buses | 568.0 ms | 62.9 ms |
| Show all network buses | 1,746.7 ms | 85.5 ms |
| Drag with all network buses | 1,763.7 ms | 83.3 ms |
| Focus largest shared network | Watchdog timeout | 69.2 ms |

All 29 before/after layout comparisons that completed on both versions preserved
exact geometry. Four baseline shared-network focus/focus-drag probes at 350/700
pairs hit their 30-second watchdog; optimized versions completed. Their geometry
cannot be compared against an unfinished baseline. Full phase/scaling evidence
is in `artifacts/interaction-audit/layout-comparison.json`, with the latest
repeated timings in `layout-final-verified/results.json`.

Fractional focused-group drag takes 4.57, 18.63, and 46.80 ms at 100, 350,
and 700 pairs respectively. These measurements exercise the exact placement
path with non-integer movement instead of relying only on aligned group drags.

The inventory and correlation probes use synthetic observed data entirely in
memory. Five-iteration mean CPU times were:

| Workload | Baseline | Optimized |
| --- | ---: | ---: |
| Inventory mapping, 100 pairs | 1.75 ms | 0.87 ms |
| Inventory mapping, 350 pairs | 16.67 ms | 3.44 ms |
| Inventory mapping, 700 pairs | 70.04 ms | 7.55 ms |
| Correlation, 2,000 flows | 1.84 ms | 0.28 ms |
| Correlation, 7,000 flows | 25.36 ms | 1.06 ms |
| Correlation, 14,000 flows | 101.56 ms | 2.20 ms |

Inventory now indexes resource identity; dense correlation uses ordered interval
summaries instead of comparing each untagged flow with every tagged flow.
Evidence is in `artifacts/interaction-audit/inventory-correlation-results.json`
and its referenced logs. These tests make no live inventory or capture requests.

## Causes addressed

- Focus, selection, resource headings, and traffic lookup repeatedly searched the
  full topology. Prepared ownership/adjacency indexes and cached membership make
  unchanged-frame lookup local; a bulk visibility action now updates the set and
  reflows once.
- Layout and routing repeatedly scanned all edges to count NICs, discover peers,
  and find attachments. Per-preparation indexes remove those inner scans. A
  collision index and exact placement jumps avoid repeatedly walking through
  large occupied areas when focusing shared networks.
- Network-only isolation repeatedly searched previously occupied placement
  rows. Merged forbidden-center intervals preserve exact floating-point placement
  while skipping occupied ranges. The isolated native bus/regex/Hide transition
  fell from approximately 7/82/349 ms to 2.89/9.68/19.32 ms at 100/350/700 pairs.
- Tor property rendering built every expanded NIC form, even far outside the
  viewport. Variable-height row virtualization retains active focus and nearby
  keyboard targets. Reference menus populate their options when opened and draw
  visible rows.
- YAML preview repeatedly serialized and laid out the full document. It now
  caches serialization against the exact config snapshot and renders visible
  source lines; full-text copy remains available.
- Live inventory mapping and dense flow correlation used nested searches.
  Resource identity indexes and ordered interval summaries preserve the existing
  matching rules while reducing repeated scans.

## Native Tracy interaction captures

The traces matching the complete matrix are under
`artifacts/interaction-audit/tracy/final-tor-700/` and
`final-yaml-700/`, with `capture.tracy`, exported zone CSVs, screenshots, action
timestamps, binary/fixture hashes, and `analysis.json`. The capture driver uses
only `view.focus`, panel-open, and hold scenario actions, with recording disabled,
then sends mouse events only to the viewer window whose PID it launched. The
backend is `http://127.0.0.1:9` with an empty token and `/usr/bin/false` as the VM
executable. No backend is started or used.

The screenshots verify Tor1 selected with 1,403 expanded NIC entries and scrolling
to entries 24–28. Settled native scopes (after four seconds) show the list at
0.809 ms median / 0.913 ms p95 and the entire Properties panel at
2.43 / 2.83 ms. The first list measurement still takes approximately 63 ms.
The complete Tor UI pass takes 21.05 ms median; native paint including graphics
submission takes 26.22 ms. This is not a 60 FPS result for that dense view.

YAML serialization occurs once, taking 36.9 ms. Subsequent preview rendering is
0.057 / 0.090 ms median/p95, while the complete UI pass is 6.48 ms median.
The full native frame is 16.59 ms median, including display pacing. These scenarios
use a shorter top dock than the browser audit, so compare their named scopes,
not native and browser total frame times directly.

These captures use native binary SHA-256
`0f8113888d9758ed43744256c801a589fdbf9c7551a9d135ceb9bdf0fdb79958`,
matching the complete matrix's release build and source.
Earlier successful captures remain under `pre-routing-*`; interrupted browser
matrices remain under `pre-vacancy-700` and `pre-static-fixes-700`.
Rejected pilot captures are explicitly named `failed-*`, `rejected-*`, or
`diagnostic-*` and are excluded from these timings.

## Validation and filter-cache follow-up

The complete serial workspace suite with all features passed: 316 tests passed
and 9 were ignored; benchmark probes were executed separately. Native and WASM
Clippy also passed.

A correctness review after the complete matrix found that cached Properties row
heights did not invalidate when the property filter changed. The fix includes
the filter in the cache key. Its object-array regression reproduced a stale
12,140 px list versus a freshly measured 4,519 px list before the fix, then passed
afterward. All 8 Properties tests, native Clippy, and native/web release builds
passed for this follow-up. The complete matrix remains associated with its
original snapshot; the follow-up artifacts are under `final-filter/` and
`final-filter-700/`.

Both targeted 700-pair browser cases passed on the follow-up build:
`properties-filter` and `tor-properties`, with exact model preservation and no
page errors or backend requests. Their steady callback medians were 29.9 ms for
filtered Properties and 35.4 ms for expanded Tor NIC scrolling. The 78-case
matrix was preserved rather than relabeled as a complete rerun of this change.

Fresh native captures are in `tracy/final-filter-tor-700/` and
`tracy/final-filter-yaml-700/`, under `artifacts/interaction-audit/`. They use
binary SHA-256
`08c6887f6b207085faedd04726cee8dd9a79c2b3e5a9790f7325ee8c809586d6`,
recorded with the rebuilt web files in `final-filter/snapshot.json`.
Both app and capture processes exited successfully, and screenshots confirm the
intended scrolling. After four seconds, Tor list median/p95 was 0.817/0.930 ms,
Properties 2.33/2.79 ms, complete UI 20.81 ms median, and native paint 26.19 ms
median. The editor's YAML serialization scope occurred once at 35.6 ms; preview
median/p95 was 0.059/0.091 ms, complete UI 6.49 ms median, and native frame
16.59 ms median.

The packaged browser smoke test passed on the follow-up build. The persistent
offline viewer loaded 7,715 nodes and 18,218 edges with zero diagnostics or errors;
every request was a local GET.

## Remaining bounds

The fixes remove the observed repeated scans and whole-document rendering work;
they do not make every operation constant-time or guarantee 60 FPS. Exact config
comparison remains proportional to document size. A property list's first
measurement is proportional to its fields, and warm list metadata still requires
iteration. Dense fully visible graphs retain work proportional to their geometry.
Reconciliation and local block placement can step through occupied slots;
fractional focus placement and routing-channel search also depend on geometry.
The exact A* router can still visit a Cartesian obstacle grid for adversarial
cases. Its fast paths preserve the existing result and do not truncate search.
On a grid of at most 2^18 cells it keeps the state of every cell in flat arrays
and marks every blocked step before searching; that lowers its cost per cell
without changing the cells it visits or the route it returns. Route repair finds
the cards near a cable through a spatial index instead of walking every card.
Removing the identified unconditional all-pairs scans does not establish a linear
bound for every possible layout.

Large SVG export remains proportional to output size: the 700-pair export produces
about 90 MB and takes approximately 2.88 seconds. Oversized PNG rejection now
checks dimensions before generating that SVG, reducing the measured rejection
from 1,879 ms to 24.9 ms. These are isolated export probe timings, separate from
browser callback measurements.

## October 26 follow-up: 700-pair audit

This pass starts from `fce1828dfc747bb4947126398cdbd48f1f935c1f` and uses only
the existing 700-pair fixture: 7,715 nodes and 18,218 edges. Evidence is under
`artifacts/performance-pass-2026-10-26/`. Its `baseline-results.json` selects the
authoritative result for each of the 26 browser cases, preserving the original
summary paths and exclusions. `baseline-snapshot.json` and
`after-snapshot.json` record the source/build and fixture hashes.

Normal sweeps use headed Chrome 156.0.8078.47, the NVIDIA RTX 6000 Ada OpenGL
renderer, a 1500×960 viewport, DPR 1, and 20 driver steps. The six-step Rust-scope
captures are separate attribution runs. Each case starts in a fresh context;
the existing request gate and exact exported-topology checks remain enabled.
Timing runs are serialized with compilation and native probes.

The harness now closes the initial connection popup after document loading.
Camera-pan selection checks and grid-dot checks reject ambiguous background
patches. The selected-pan workload uses a visually verified canvas origin.
The earlier `before/navigation` and `before-navigation-verified/navigation`
samples dragged a BMC and a device respectively, and are excluded even though
their topology invariants passed. The accepted `before-complete/navigation`
sample uses the corrected workload. `navigation-check/` independently confirms
unchanged selection and no scene/synchronization rebuilds during its pan phases.
Screenshots also verify Tor1's 1,403 expanded NICs, regex error/recovery, and
separate card versus group movement.

### Changes and causal evidence

- Overview synchronization retains topology-derived placement constraints across
  drags. Existing positions can be clamped without rebuilding grouping and
  ordering. Missing/replaced cards and changed ordering take the full path;
  a rejected fast path leaves positions untouched before that fallback.
- Scene reuse distinguishes focus highlighting from geometry changes. Compact
  views reuse geometry when regex membership changes; isolation still changes
  the visible topology, and bus views still invalidate when focus reveals
  selected networks.
- Node painting submits the original ordered primitives in batches, reducing
  repeated painter-state access. Shape-equivalence checks preserve layering,
  arrow/text behavior, colors, opacity, and geometry across themes and zooms.
- Properties checks resource presence through its typed collection, eliminating
  the first of two per-frame serializations of the selected resource. Closed
  lifecycle dialogs no longer compare the complete document against its dirty
  baseline; a visible confirmation still evaluates the current document.

`drag-constraints.json` compares cached synchronization with the complete
algorithm on 25 cases with exactly equal resulting positions: 17 use the fast
path and eight exercise fallback. Across the 17 fast-path cases, median native
CPU time is **27.91 ms → 0.46 ms**. This measures synchronization alone, excluding
routing, painting, tessellation, editor panels, and GPU submission. It is not a
whole-frame speedup, and fallback cases retain the full algorithm's cost.

The separate browser trace confirms the same path: six group-drag updates reduce
median `graph.sync.rebuild` from **67.55 to 2.20 ms**, with 1.60 ms in cached
constraints. Scene reconstruction remains **126.85 → 124.75 ms**. Valid-regex
entry makes zero scene rebuilds after the change, versus one before. Expanded
Tor scrolling makes 18 resource serializations for 18 Properties passes, versus
36 before. These instrumented scope timings attribute the changes; the normal
callback measurements below remain the interaction comparison.

```sh
VMCTL_VIS_PROFILE_STACK="$PWD/artifacts/scale-700-local/vm-700.yaml" \
  cargo test --release -p vmctl-vis-ui --lib --features profile \
  profile_stack_drag_constraints -- --ignored --nocapture
```

The baseline instrumented inverse/Hide steady phase measured a 25.25 ms median
edge scope, 4.5 ms for cards, and 49.0 ms for the complete UI scope. WebGL upload
calls consumed 18.4 ms per rendered frame while submitting about 39.1 MB.
These figures are in `before-scope-summary.json` and
`before-scopes/focus-inverse/`; scope nesting means they must not be added as
independent costs. Upload API time can include driver blocking and does not
measure GPU completion. This dense view remains dominated by geometry and
submission work.

`native-interactions.json` retains 17 CPU-only graph workloads, including
selection, focus, buses, group movement, and traffic. It separates transition
work, painting, and tessellation. These probes exclude the full editor and
graphics driver, and their workload-specific focus sets differ from the browser
cases. They provide supporting path coverage rather than browser FPS estimates.

### Browser comparison

All 26 before and all 26 after cases passed with exact exported-topology
preservation, no page errors, no context losses, and no backend or external
requests. `comparison.json` selects the authoritative results and verifies the
fixture, browser, renderer, step count, and graph size match. Values below are
rendered animation callback
durations, including CPU work and graphics submission. Cold maxima and steady
medians are labeled separately; interaction wall times include driver waits and
are not substituted for callback costs.

| 700-pair operation | Baseline | After |
| --- | ---: | ---: |
| Valid regex entry, maximum callback | 186.5 ms | 54.8 ms |
| Regex recovery, maximum callback | 189.8 ms | 48.5 ms |
| Card drag, maximum callback | 240.7 ms | 172.2 ms |
| Card drag, p95 callback | 234.6 ms | 166.7 ms |
| Group drag, p95 callback | 231.7 ms | 164.3 ms |
| Isolated focus, median steady callback | 16.7 ms | 12.2 ms |
| Inverse/Hide focus, median steady callback | 85.1 ms | 84.9 ms |
| Expanded Tor NIC scroll, median callback | 37.7 ms | 36.4 ms |
| Fitted camera pan, median callback | 46.2 ms | 52.3 ms |
| Selected camera pan, median callback | 30.2 ms | 28.1 ms |
| Filtered Properties, median steady callback | 33.7 ms | 40.0 ms |
| YAML preview, median steady callback | 11.5 ms | 14.4 ms |

A separate six-case before/after repeat confirms the larger improvements:
card-drag p95 **236.3 → 170.4 ms**, group-drag p95 **233.0 → 166.3 ms**, and
valid-regex maximum **184.8 → 51.9 ms**. All twelve repeat cases passed;
`repeat-comparison.json` retains their complete phase data.

Steady timings varied between sweeps. The repeat's fitted-pan median was
47.0 → 40.3 ms, filtered Properties 36.6 → 30.5 ms, and YAML 15.2 → 12.2 ms;
their first-sweep changes went in the opposite direction. These measurements
do not establish a consistent gain or regression for those paths. The dense
inverse view is effectively unchanged. This pass reduces drag/focus stalls;
it does not establish 60 FPS for the full 700-pair editor.

The release visualization-library suite passed **216 tests**, with nine ignored
probes, and native Clippy passed. The exact constraint comparison above was run
separately. `visual-qa.json` records 102 screenshot comparisons: all 26 initial
states and 25 final states match exactly. The remaining final image differs only
in reference-dropdown scroll settling; options and selection match. Other small
intermediate differences are single pixels differing by one channel level.
The new Tor scroll screenshot shows expanded entries 102–108. No user-visible
strings changed in this pass.

The next performance targets are the remaining scene/routing reconstruction
during drags and the dense view's repeated cable tessellation and uploads.
Any retained geometry approach must preserve screen-space stroke widths,
pixel snapping, clipping, highlighting, and selection hit areas. Primitive
batching in this pass preserves the geometry volume; it does not address that
submission cost.
