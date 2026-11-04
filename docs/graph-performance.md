<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# Graph navigation performance

## October 15: editor work and GPU submission

The current editor is instrumented with the Rust [`profiling`](https://docs.rs/profiling/1.0.18/profiling/)
crate. Normal builds leave the scopes disabled. `--features profile` enables its
tracing backend, including egui/eframe's existing scopes. Application scopes cover
the UI pass, topology projection, resource reads, property forms, live state,
graph drawing, layout, and routing.

The new measurements use the current NICo/DPF example (63 nodes, 80 edges), Chrome
155, and a fixed 1500×960 viewport at DPR 1. Generated evidence is under
`artifacts/profiling-2026-10-15/`. Profiling-enabled runs identify causes; the
before/after callback measurements below run without an active Rust subscriber
to avoid charging instrumentation overhead to the application.

### Changes, with no persistent topology or scene cache

- The UI projected the same document three times per pass, before the sidebar,
  properties, and graph. It now projects once and passes that local topology
  through the frame. Actual edit handlers update it immediately after create,
  rename, delete, property changes, and toolbar undo/redo. Keyboard undo/redo runs
  before the first projection. Nothing is retained between frames.
- Resource enumeration serialized every nested property in the entire document.
  It now reads the typed maps' keys directly. Looking up a resource serializes
  only that resource. The stack settings form copies only `name`, `version`, and
  their field schemas, then applies edits to a copy of the full typed config.
- Labels that fit inside their card/header now share the canvas clip rectangle,
  allowing egui to combine their drawing with adjacent geometry. Overflow still
  uses the original clip, with glyph overhang and pixel-rounding margins checked.
  The before/after fitted screenshots are pixel-identical.
- `just web`, `just run`, `just editor`, and example launchers now select release
  builds. `just web-dev` and `just run-dev` keep the debug workflows explicit.
  Direct `cargo run` and `trunk serve` still default to debug unless passed
  `--release`.

In the fitted-pan Rust trace, 274 rendered frames used **822 topology projections
before, 274 after**. Inclusive property-panel time fell from 0.44 to 0.11 ms/frame;
resource enumeration from 0.20 to 0.02 ms/frame. These scope timings include
instrumentation overhead and should not be added together (parent scopes include
children).

| Optimized, headless SwiftShader | Before median | After median | Before p95 | After p95 |
| --- | ---: | ---: | ---: | ---: |
| Pan fitted graph | 2.8 ms | 2.1 ms | 3.5 ms | 3.5 ms |
| Zoom | 2.4 ms | 2.0 ms | 3.5 ms | 2.8 ms |
| Pan zoomed graph | 2.1 ms | 1.7 ms | 2.8 ms | 2.3 ms |

Zoom averaged 52.6 draw calls/frame before and 32.4 after. Fitted labels often
still require clipping, so fitted-pan draw calls remain 60. No optimized callback
in these runs exceeded 16.7 ms. The debug baseline was much slower: fitted-pan
median 18.7 ms/p95 22.2 ms, with 63 synchronous `getError` calls per rendered frame
and approximately 7.3 ms/frame inside those calls alone.

The same fixes reduced debug medians to 17.0 ms (fitted pan), 11.3 ms (zoom), and
8.4 ms (zoomed pan). Debug error checks still make fitted panning too slow for a
60 Hz budget, which is why the interactive shortcuts now default to release.

The verified desktop run used the NVIDIA RTX 6000 Ada through ANGLE/OpenGL,
with the zoom anchor safely inside the graph rather than at the toolbar boundary:

| Optimized, desktop GPU | Before median | After median | Before p95 | After p95 |
| --- | ---: | ---: | ---: | ---: |
| Pan fitted graph | 2.5 ms | 1.9 ms | 3.0 ms | 2.5 ms |
| Zoom | 2.2 ms | 1.6 ms | 3.1 ms | 2.3 ms |
| Pan zoomed graph | 2.0 ms | 1.5 ms | 2.7 ms | 1.9 ms |

Browser animation cadence was 16.7 ms median / 16.8 ms p95 in all three phases,
both before and after. These are `before-desktop-verified` and
`after-desktop-verified`; the earlier `*-desktop` runs did not apply the full zoom
gesture and are excluded. The script now keeps its zoom anchor inside the graph
and refreshes the pointer position during wheel input.

The native release trace used the same NVIDIA GPU through Vulkan, at the
desktop's restored 2490×1376 window size. In the 1.5–10 s navigation interval,
412 UI passes made 412 topology projections. UI time was 0.97 ms median / 1.74 ms
p95; tessellation was 0.67 / 1.73 ms. The complete native frame scope was
16.48 / 16.88 ms, including 13.90 / 14.69 ms acquiring the next swapchain image.
That waiting pattern is consistent with pacing to the display, not continuous
CPU work. The largest native frame in that interval was 25.92 ms, so this is not
a claim of zero occasional stalls. Evidence: `native-trace.json`,
`native-summary.json`, `native.log`, and the before/after gesture screenshots.

### Capture and inspect

Browser scopes use `tracing-wasm` User Timing entries. Build with `profile` and
open `?editor&profile` to see Rust names in DevTools Performance. The optional
collector is bounded at 100,000 scopes and can be drained with
`window.vmctlProfile.take()`. The script saves `rust-scopes.json`, a Perfetto/Chrome
`rust-trace.json`, and per-phase summaries; it rejects empty or overflowing
captures. Without `?profile`, the profiling build installs no subscriber.

```sh
trunk build --release --features profile --dist artifacts/profile-site
uv run scripts/profile_web.py --dist artifacts/profile-site --profile \
  --out artifacts/profile-scopes
# Measure timings separately, with Rust instrumentation inactive:
uv run scripts/profile_web.py --dist artifacts/profile-site \
  --out artifacts/profile-timing
# Exercise the actual desktop GPU/display (needs DISPLAY on Linux):
uv run scripts/profile_web.py --dist artifacts/profile-site --headed \
  --browser /usr/bin/google-chrome --out artifacts/profile-desktop
```

Add `--software` to force SwiftShader for a controlled comparison. The summary
records the actual renderer, browser version, viewport, DPR, draw-call counts,
WebGL error-check costs, and browser animation-frame cadence. Rendered callbacks
are identified by draw calls, including callbacks shorter than 1 ms. The older
benchmark discarded those callbacks and did not report renderer or cadence.

Native scopes use `tracing-chrome`; the file is flushed when the window closes.
The renderer adapter is printed to stderr when capturing. No subscriber is
installed unless `VMCTL_VIZ_TRACE` is set:

```sh
mkdir -p artifacts/performance
VMCTL_VIZ_TRACE=artifacts/performance/native.json \
  cargo run --release --features profile -- --editor tests/fixtures/large-topology.yaml
# For a window-free graph/layout/tessellation trace:
VMCTL_VIZ_TRACE="$PWD/artifacts/performance/native-graph.json" \
  cargo test -p vmctl-viz-vis --features profile profile_nico_navigation -- --ignored --nocapture
```

Open either trace in Perfetto or a Chrome trace viewer. The native capture measures
CPU scopes and submission; GPU completion is outside its coverage. CPU callback
duration and animation cadence are also distinct: the optimized headless run had
roughly 2 ms fitted-pan callbacks but roughly 33 ms browser cadence. Use the
verified desktop measurements above when assessing interactive performance.

## October 14 investigation (historical)

The October 14, 2026 investigation used
`tests/fixtures/large-topology.yaml`: 63 resources, 80 connections, and a TOR
with 33 NICs. The baseline was commit `c00d6a1`, using Rust 1.95.0 and Chrome
155.0.8059.79 on Linux.

## Causes and changes

1. **Continuous font rasterization.** Every zoom frame requested a different
   floating-point font size. Egui had to rasterize glyphs and update its font
   texture repeatedly, including for offscreen labels. The CPU profile spent
   most of its graph time in `FontCell::allocate_glyph_uncached` and text layout.
   The graph now lays text out at half-octave raster sizes and scales the glyph
   geometry to the exact displayed size. This limits raster scaling to about
   19% while keeping zoom motion continuous. Offscreen cards/bands and clipped
   header/port labels skip text layout. Interaction registration remains intact
   so dragging across the viewport boundary still works. Exports use zoom 1
   with their original exact font sizes and metrics.
2. **Redundant layout and routing.** Both the toolbar and canvas synchronized
   the layout every frame. Even with all positions already present, this ran
   placement ordering and network ranking again. Overview synchronization now
   exits once all nodes have positions. NIC routing also sorted the same column
   separately for every edge: the TOR alone did that 33 times per frame. Each
   source's column ordering now computes all its routes together. Routes are
   rebuilt with the scene so dragged bands/cards and topology edits still take
   effect immediately, including distinct tracks for parallel NICs.
3. **Development build overhead.** Native and Wasm development builds are
   unoptimized. Additionally, `egui_glow` enables `check_for_gl_error!` under
   `debug_assertions`, issuing synchronous `getError` calls around draw calls.
   These dominate much of the remaining browser debug-build panning time.
   Use an optimized build when judging interactive responsiveness:

   ```sh
   just web-ui
   cargo run --release -- tests/fixtures/large-topology.yaml
   ```

## Shared renderer measurements

The CPU-only benchmark runs real egui graph frames and tessellation without a
window or GPU. Both native and browser builds use this graph implementation.
These are local debug-build measurements, not native presentation FPS; they
exclude the surrounding editor panels and GPU submission.

| Interaction | Before median | After median | Before p95 | After p95 |
| --- | ---: | ---: | ---: | ---: |
| Pan fitted graph | 7.30 ms | 3.93 ms | 10.04 ms | 4.18 ms |
| Continuous zoom | 52.40 ms | 2.73 ms | 73.79 ms | 9.00 ms |
| Pan zoomed graph | 6.73 ms | 1.52 ms | 6.83 ms | 1.53 ms |

Zoom texture updates fell from 82 to 22 across 120 frames. The benchmark is
ignored during normal tests so machine speed does not become a flaky assertion:

```sh
cargo test -p vmctl-viz-vis profile_nico_navigation -- --ignored --nocapture
```

Normal regression tests assert that smooth zoom reuses glyph textures, preserves
text anchoring, and does not rasterize offscreen graph labels. Existing tests
cover route ordering after dragging, parallel NICs, visibility, selection,
focused networks, and SVG/PNG exports.

## Browser profiling

With the TOR label kept visible during zoom, the unoptimized browser build
improved as follows (animation callback time, same browser and viewport):

| Interaction | Before median | After median | Before p95 | After p95 |
| --- | ---: | ---: | ---: | ---: |
| Pan fitted graph | 30.1 ms | 25.1 ms | 33.8 ms | 29.7 ms |
| Zoom toward TOR | 61.5 ms | 11.0 ms | 132.8 ms | 23.7 ms |

The remaining debug-browser pan cost is dominated by WebGL error checks.
The local evidence is in `artifacts/performance-tor-before/` and
`artifacts/performance-tor-after/`; these generated artifacts are gitignored.

The fixed optimized browser build measured **2.7 ms median / 4.7 ms p95** for
fitted panning and **2.0 ms median / 3.1 ms p95** for zoom. None of its measured
callbacks exceeded 16.7 ms. This is CPU/submission timing, not a guarantee of
display FPS. Its profile and screenshots are in `artifacts/performance-release/`.
The packaged-browser smoke test passed uploads, editing/replacement, all five
download formats, invalid input, and the full NICo/DPF topology with no browser
errors.

```sh
# Profile the currently served build (avoid editing/reloading during the run):
uv run scripts/profile_web.py --url http://127.0.0.1:8080/ --out artifacts/performance

# Or profile a stable packaged build in an isolated temporary HTTP server:
just web-build
uv run scripts/profile_web.py --dist dist --out artifacts/performance-release

# Test an isolated optimized build without replacing a running dev server's dist:
trunk build --release --dist artifacts/performance-release/site
uv run scripts/check_web.py --dist artifacts/performance-release/site
```

Add `--browser /path/to/chromium` to use an installed Chromium. Otherwise install
Playwright's browser with `uv run --with 'playwright>=1.64,<2' playwright install chromium`.
The script loads and verifies
the actual YAML through drag-and-drop and the topology download, then pans,
zooms around the TOR card, and pans again at a fixed 1500×960 viewport. It saves
screenshots, topology JSON, raw callback durations, a summary, and a Chrome
DevTools `.cpuprofile`. It rejects page errors or reloads during profiling.

The timings measure animation callback CPU work and graphics submission, not
GPU completion or input-to-display latency. Summaries exclude callbacks shorter
than 1 ms (eframe also schedules idle callbacks); all callbacks remain in
`frames.json`. Headless Chromium allows SwiftShader, so absolute browser timings
depend on the graphics environment. Compare runs using the same build profile,
browser, viewport, input sequence, and otherwise idle machine. Browser debug
timings and optimized timings must be reported separately.

## October 26: 700 host/DPU pairs and Tracy

The local scale fixture expands the demo fabric manifest into 700 hosts,
700 DPUs, their 1,400 BMCs, 1,400 shared devices, and the retained fabric,
controllers and storage. The resulting desired topology has 7,715 nodes and
18,218 edges. The manifest, generator, screenshots, timing data and traces are
under the ignored `artifacts/fabric-700-local/` directory. No stack was deployed.

This fixture preserves the demo's wiring: both uplinks from each DPU terminate
on `tor1`, while `tor2` connects storage. Expanding that pattern gives `tor1`
1,403 virtual NICs. It is a concentrated-hub stress test, not a physical DSX or
DGX SuperPOD reference design. The visual group grid does not change connectivity.
Physical reference designs distribute endpoints across leaf/spine fabrics and
depend on the selected hardware generation; see NVIDIA's
[GB200 SuperPOD network fabrics](https://docs.nvidia.com/dgx-superpod/reference-architecture-scalable-infrastructure-gb200/latest/network-fabrics.html).

### Trace findings and fixes

The original browser failed to finish its first frame during a 267-second
observation. The native Tracy capture confirms the first frame was still inside
`layout.place_near` after 33.46 seconds in that call. Its exhaustive search
visited a large grid of candidate positions and scanned existing cards for each
candidate, even after finding the best available position. The bounded search
preserves the same score and tie-breaking order while stopping once further
candidates cannot improve the result. A regression compares it with the original
exhaustive algorithm over varied obstacles and preferred positions.

Tracy also identified repeated connected-component traversal, network-member
scans, NIC column calculations, attachment path construction, and resource
visibility scans. Layout and routing now build indexes, and exact snapshots reuse
projected topology and graph scenes across camera-only frames. Direct edits,
undo, reloads, topology changes, visibility, focus, moved resources and layout
settings invalidate the appropriate caches. Unchanged frames share an immutable
topology allocation; runtime observations copy on write, and edits replace the
frame's projection. Connection visibility is cached independently of camera
movement and invalidated by connection controls. Properties enumerates names
only for actual reference fields and only from the referenced collection.

The resource list reserves space for offscreen rows without constructing their
widgets, while retaining requested/focused rows and nearby keyboard targets.
Visibility checks skip graph scans when no focus set is hiding resources.
Graph rendering culls offscreen geometry and omits labels clipped below two
physical pixels. These labels return when zoom makes them readable; diagram
exports keep their normal sizing.

Machine groups now use a row-major grid with three columns by default. The
`Group columns` control accepts 1–12 columns and persists the preference. Each
host/DPU/device/power group stays together; shared upstream resources stay above
the grid. Column changes reflow the layout and invalidate geometry caches.
`tests/fixtures/grid-groups.yaml` exercises seven groups across three rows,
including shared upstream resources and partially filled final rows.
Wheel zoom uses the same minimum scale as Fit so a large fitted stack does not
jump to a much larger scale on the first wheel event.

### Native Tracy capture

`profile-tracy` extends the existing tracing backend of the `profiling` crate.
It supports the existing Chrome trace feature at the same time and keeps
`--all-features` builds valid. Normal runs install no subscriber. Tracy listens
only on loopback, and application/network log payloads are excluded. Scope names
cover YAML decoding, projection, cached/rebuilt topology, resource lists, layout,
grouping, placement, routing, cached/rebuilt scenes, painting and tessellation.
Frame-mark events are retained for the Tracy timeline.

Build with `cargo build --release --features profile-tracy`. This lockfile uses
Tracy 0.14.0; use a matching collector/viewer. Start the collector in one terminal:

```sh
tracy-capture -a 127.0.0.1 -p 8086 -o /tmp/fabric-700.tracy -s 20
```

Then launch an offline local editor in another terminal:

```sh
VMCTL_VIZ_TRACY=1 VMCTL_VIZ_TRACY_WAIT_MS=10000 \
  target/release/vmctl-viz artifacts/fabric-700-local/vm-700.yaml \
  --backend http://127.0.0.1:9 --vm-bin /usr/bin/false
```

No launcher is started; connection attempts to the unused port fail.
`VMCTL_VIZ_TRACY_WAIT_MS` optionally waits for the collector before parsing and
layout, with a maximum of 60 seconds. Set `VMCTL_VIZ_TRACE=/tmp/trace.json` as
well to collect the existing Chrome-format spans. The headless scenario parent
does not initialize capture; the rendering child does.

Two ignored CPU benchmarks accept an explicit local manifest and never invoke
vmctl or start a backend:

```sh
VMCTL_VIZ_PROFILE_STACK="$PWD/artifacts/fabric-700-local/vm-700.yaml" \
  cargo test --release -p vmctl-viz-vis --lib profile_stack_layout \
  -- --ignored --nocapture
VMCTL_VIZ_PROFILE_STACK="$PWD/artifacts/fabric-700-local/vm-700.yaml" \
  VMCTL_VIZ_PROFILE_FRAMES=8 \
  cargo test --release -p vmctl-viz-vis --lib profile_stack_navigation \
  -- --ignored --nocapture
```

The first separates parsing, projection, initial layout, routing and cached
preparation. The second measures fitted pan, zoom, zoomed pan and selection,
including CPU tessellation. These are CPU timings, not display FPS. Use the
browser callback/cadence harness for the complete UI and graphics submission.

### Final native trace

`tracy/final2-700.tracy` captures the completed implementation; the separate
`tracy/final2-700-selected.tracy` capture selects DPU 1 in the actual editor and
includes its Properties form. Both processes exit normally. Source paths,
timings, CSV exports and selected-state measurements are retained beside them.

| Measurement | Earlier capture | Final capture |
| --- | ---: | ---: |
| First UI frame, original versus final | Still blocked at 35 s | 493 ms |
| Resource list, intermediate versus final median | 113.16 ms | 0.80 ms |
| Initial NIC routing, intermediate versus final | 651.81 ms | 35.89 ms |
| Topology cache, before shared allocation versus final median | 6.81 ms | 1.93 ms |
| UI work, intermediate versus final median | 177.12 ms | 23.89 ms |

The final selected-resource capture measures 22.25 ms median UI work after the
selection settles. Full native UI/paint work in the fitted trace is 48.78 ms
median with Tracy enabled; tessellation remains a significant cost when the
entire graph is visible. These results establish removal of the stalls and
repeated work, not a 60 FPS claim for the complete 700-pair overview.

### Final browser measurement

The optimized browser build loaded the complete YAML in **1.56 seconds**, versus
the original build still blocked after 267 seconds. Measurements use headed
Chrome 156, NVIDIA RTX 6000 Ada graphics, a 1500×960 viewport and DPR 1. They
exclude page startup and measure animation callback CPU/submission work.

| Interaction | Median callback | p95 callback |
| --- | ---: | ---: |
| Pan entire fitted graph | 48.2 ms | 51.4 ms |
| Zoom toward visible groups | 33.4 ms | 45.2 ms |
| Pan visible groups | 24.4 ms | 28.4 ms |
| Pan selected group with Properties | 42.9 ms | 47.3 ms |

`scale-700-grid/` contains the final summary, raw frames, CPU profile, downloaded
topology and screenshots. The final shared-topology, edge-visibility and
Properties fixes reduced visible-group panning by 43.5% and selected-group
panning by 38.2% against the identical valid workload retained in
`scale-700-before-finalopt/`. Earlier runs that zoomed into empty space or dragged
a card instead of the camera are excluded from comparisons. The final run had
no page errors, context losses or backend requests.

The local fixture can be opened at `http://127.0.0.1:8897/` while the artifact
server is running. Restart it with:

```sh
python3 artifacts/fabric-700-local/serve.py
```

### Interaction audit after checkpoint ac506ad

The follow-up audit expands the navigation workload to focus, inverse isolation,
bulk visibility, dragging, layout switches, properties, YAML, and editing at
100/350/700 pairs. Its reproducible browser harness, baseline provenance, timing
tables, and native probe evidence are in
[interaction-performance.md](interaction-performance.md).

Additional preparation and UI changes include:

- Reference dropdowns enumerate borrowed names only while open; virtual rows
  limit widget construction. Large property arrays reuse exact measured item
  heights, invalidating on values, style, scale, width, or disclosure changes;
  focused items and keyboard neighbors remain registered.
- YAML serialization shares the exact document snapshot used for topology
  invalidation. Only visible source rows receive glyph layout; Copy retains the
  complete serialized document.
- Runtime identity matching indexes observations once and preserves aliases,
  duplicate-observation precedence, and runtime-name collisions. Extra runtime
  nodes use indexed ownership/name lookup and reuse immutable projections while
  their identities remain unchanged.
- Typed resource edits deserialize only the selected resource, preserving
  atomic validation and full undo/redo snapshots without a whole-document JSON
  round trip. Repeated title dirty checks share one comparison.
- Traffic correlation uses ordered range summaries and an offline interval
  sweep: O(F log F) time and O(F) storage, including the dense case where every
  tagged/plain flow has the same connection. Ambiguous VNIs and nearest-evidence
  tie-breaking remain unchanged and are checked against exhaustive results.

The per-frame document snapshot comparison remains linear in document content;
public direct mutations, reloads, and undo must still invalidate caches. Property
list metadata traversal is linear in list length; expensive widgets and layout
are restricted to visible, changed, or focused rows. These are distinct from the
removed per-resource graph scans and per-field option enumeration.
