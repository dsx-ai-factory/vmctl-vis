# Graph navigation performance

The October 14, 2026 investigation used
`examples/nico-fabric/nico-dpf.yaml`: 63 resources, 80 connections, and a TOR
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
   just web --release
   cargo run --release -- examples/nico-fabric/nico-dpf.yaml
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
Playwright's browser as described in the README. The script loads and verifies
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
