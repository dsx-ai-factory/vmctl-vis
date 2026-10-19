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
