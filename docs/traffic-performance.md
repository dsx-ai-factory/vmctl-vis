<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# Live traffic performance

## October 16, 2026

The workload used 32 running Ubuntu VMs, 17 networks, and 96 NIC attachments
(49 graph resources). Every VM had an admin NIC, a rack NIC, and a fabric NIC.
`just traffic` generated real UDP, HTTP, and VXLAN traffic at `--pps 200` across
its six eight-second phases. Capture covered all 17 networks, filled the 2,048-row
flow log, and observed VNIs 5001–5004. The existing tutorial deployment was not
part of the test.

Evidence, the exact manifest, CPU profiles, Rust traces, screenshots, and raw
timings are in `artifacts/profiling-2026-10-16/` (gitignored).

### Root causes and changes

- **Repeated search work.** Each animated frame formatted and searched all
  retained flows, even when the snapshot and filter had not changed. The table
  now reuses matching row indices until the snapshot revision, filter, or clear
  marker changes. Paused logs keep their own revision; resuming uses the current
  snapshot. Capture and graph filtering continue independently.
- **Double decoding.** Each approximately 0.8 MB snapshot was parsed into a
  generic JSON tree in the HTTP callback, then converted to typed flows on the
  UI thread. Capture replies now decode directly to their typed representation
  in the callback. Native HTTP callbacks run away from the UI thread; browser
  callbacks still run on the browser thread, but avoid the intermediate tree.
- **Offscreen pulse geometry.** The renderer built full meshes for pulses
  outside the canvas. It now checks conservative bounds before constructing an
  invisible pulse. Bounds include every crossed bend, the widest join, and the
  antialias fringe. Fully visible cables bypass per-pulse bounds checks, avoiding
  unnecessary culling work in the fitted view. Animation still advances while
  offscreen.

The pulse's original 24 subdivisions, vertices, colors, opacity, width, density,
speed, phase, and easing are preserved. There is no adaptive tessellation or
reduced visual detail. Regression tests compare all potentially visible
triangles exactly against the unculled mesh across zooms, directions, corners,
phases, and clipping boundaries.

### Measurements

Chrome 155, NVIDIA RTX 6000 Ada through ANGLE/OpenGL, 1500×960 at DPR 1,
optimized Wasm, Rust subscriber disabled. Each phase covered a full 48-second
traffic cycle. These are rendered animation callback CPU/submission times,
including browser CPU sampling, not GPU completion times.

| Live workload | Before median / p95 | After median / p95 | Callbacks over 16.7 ms, before → after |
| --- | ---: | ---: | ---: |
| Fitted graph + flow log | 7.3 / 11.6 ms | 7.2 / 14.0 ms | 5/2880 → 29/2883 |
| Fitted graph + UDP search | 10.3 / 16.9 ms | 7.2 / 13.8 ms | 151/2828 → 10/2877 |
| Zoomed graph, log hidden | 6.5 / 10.1 ms | 4.0 / 5.4 ms | 0/2879 → 0/2877 |

The two captures observed 1.74 and 1.83 million packets, respectively. They used
the same traffic generator but different samples of a live workload. In
particular, the fitted log's p95 increased in this pair; these measurements do
not establish a uniform improvement. Evidence: `before-final/` and
`after-final/`. Draw calls per frame stayed at 95, 96, and 31 for the three views.
Browser animation cadence remained approximately 16.7 ms median / 16.8 ms p95;
occasional longer intervals remain.

Native scopes on the NVIDIA Vulkan renderer corroborate the search and decoding
causes. Excluding startup (first eight seconds), overall UI p95 fell from
6.72 to 5.06 ms, Network panel p95 from 1.99 to 0.38 ms, and the largest
`network.tick` scope from 8.15 to 1.34 ms. HTTP decoding median fell from 5.04
to 1.71 ms. These are instrumented, inclusive CPU scopes from separate live
runs, not additive timings or uninstrumented FPS. Tessellation p95 remained
approximately 4.9 ms, consistent with retaining the original pulse detail.
Evidence: `before-native/` and `after-native/`. These live browser/native traces
precede the final fast path for fully visible cables.

A subsequent comparison replayed the same 173 recorded live snapshots (about
70 seconds) into both builds. The final build includes the fully visible cable
fast path. Both fitted views used the same viewport and draw-call counts:

| Identical recorded input, 16 seconds per phase | Before median / p95 | Final median / p95 |
| --- | ---: | ---: |
| Fitted graph + flow log | 7.7 / 13.5 ms | 7.6 / 14.5 ms |
| Fitted graph + UDP search | 8.7 / 12.7 ms | 6.5 / 10.5 ms |

Search improves with identical input; fitted-view median is essentially
unchanged and p95 remains slightly higher. The final run still had occasional
long callbacks (including one 36.2 ms search callback). This pass does not claim
zero stalls or a uniform improvement. The original pulse geometry still costs
CPU to construct and tessellate. Evidence: `before-replay/`, `final-replay/`, and
`recorded-traffic.jsonl.gz`. The replay zoom comparison is excluded because the
baseline wheel gesture did not change the camera; the live zoom screenshots
were verified. The harness now refreshes pointer position during wheel input.

### Workload and validation limits

The 20-minute traffic run generated 12,684,015 UDP sends, 12,565,489 UDP receives,
and 30,500 successful HTTP requests. It also reported 400 HTTP timeouts involving
nodes 04 and 28 on fabric-4; a short repeat reported the same issue. Node 04's
fabric NIC was up but had a failed ARP entry for its peer and only 13 received
frames, while its other NICs carried traffic normally. This is a separate test
stack connectivity issue, not evidence of a visualization stall. The captures
and replay contain actual observed traffic; this was not a lossless delivery
test. Both traffic runs confirmed temporary address/tunnel cleanup.

The final workspace suite passed **181 tests, with two ignored**, using
`cargo test --workspace -- --test-threads=1`. Earlier concurrent runs had
intermittent server fixture discovery failures (missing fake stack / duplicate
registration assertions); the isolated registration check and the complete
serial run passed. No server code was changed in this pass. Optimized native
and browser builds passed, as did the live UI checks. All 32 test VMs and the
profiling backends were removed/stopped; the original four-VM tutorial remained
running. The stack manifest and profiling artifacts remain available locally.

### Reproduce

Bring up a suitable stack using the installed `vm`, then build an optimized
profiling frontend and backend:

```sh
NO_COLOR=true trunk build --release --features profile --dist artifacts/traffic-site
cargo build --release -p vmctl-viz-server
umask 077
target/release/vmctl-viz-server /path/to/stack.yaml \
  --listen 127.0.0.1:8796 --dist artifacts/traffic-site \
  > artifacts/traffic-backend.log 2>&1
```

In separate terminals, start the traffic and the capture benchmark:

```sh
just traffic /path/to/stack.yaml --duration 600 --pps 200
uv run scripts/profile_traffic.py \
  --backend-log artifacts/traffic-backend.log --stack STACK_NAME \
  --out artifacts/traffic-timing --headed --seconds 48
```

The benchmark opens the requested live manifest through the UI and verifies its
topology download, starts capture, warms up, then records the fitted graph with
the log, a UDP search, and a zoomed graph with the log hidden. Each phase lasts
48 seconds, covering an entire traffic cycle. It closes its capture afterward;
it does not start or stop VMs. Screenshots verify the camera and panel state.

For named Rust scopes, use a separate short recording with `--profile
--seconds 4`. Internal egui tracing adds substantial overhead; those durations
are diagnostic, not application frame-rate measurements. The collector is
drained every second and the script rejects overflow. Browser timing runs must
omit `--profile`. Both navigation and traffic benchmarks share the same callback
and WebGL instrumentation in `scripts/profile_frames.js`.

Add `--record artifacts/traffic.jsonl.gz` to save live snapshot responses, then
use `--replay artifacts/traffic.jsonl.gz` for an identical-input comparison.
Record longer than the planned replay (including warmup and UI transitions);
for example, record with `--seconds 48`, then replay with `--seconds 16`.
Replay substitutes only capture responses; the backend must still expose the
matching live stack and manifest. Neither mode includes the backend token in
its saved summaries or recordings.

Backend process CPU was sampled using `/proc` counters. Linux `perf` sampling
was unavailable on this host (`perf_event_paranoid=4` and no passwordless sudo).
The backend measurements therefore establish utilization, not function-level
attribution. Native UI scopes were captured using `VMCTL_VIZ_TRACE` on the NVIDIA
Vulkan renderer. GPU completion and end-to-end input latency are not measured.
The backend process averaged 11.7% of one CPU core with a one-second peak of
23.0%; this excludes the separate capture workers.

Validation includes the full workspace test suite, optimized native and Wasm
builds, direct-response decoding, filter cache invalidation through edits,
eviction, pause/resume and clearing, and unchanged visible pulse geometry.
The live UI check also exercised search/copy, paused results while packets
continued arriving, resume, empty search, resetting filters, clear, stop, and
restart.

## Pulse geometry follow-up

The first pass is committed as `156c5e8`. This follow-up keeps that commit's
pulse geometry as a test oracle and measures the renderer separately from
capture decoding and log filtering. Evidence is under
`artifacts/pulse-performance-2026-10-16/` (gitignored).

This candidate was removed from the working tree after the graphics-backend
fix below proved effective on the committed renderer. A recoverable patch is
saved at `artifacts/traffic-fixes-2026-10-16/pulse-experiment.patch`; apply it
before running the isolated benchmark below. The modest browser gains and
inconsistent tails did not justify further mesh tuning.

### Cause and implementation

The renderer allocated a mesh for every stream, repeatedly grew its vertex and
index buffers, and then handed those meshes to egui to copy into its drawing
batch. It also normalized the same cable segments repeatedly while sampling a
pulse and computed the same color for three vertices in each cross-section.

The candidate traffic layer writes directly into one mesh in the original stream
order. It reuses buffer capacity when egui has released the previous shape;
if a frame or cloned graph still holds that shape, it allocates a separate
buffer. Every frame clears and rebuilds the geometry, so pan, zoom, layout,
selection, visibility, and fading still take effect immediately. Segment and
join normals are computed once per path using the already-computed segment
lengths, and sample storage is reused.

There is no reduction in subdivisions, vertices, triangles, color precision,
antialiasing, pulse density, or animation rate. Tests compare 8,064 combinations
of paths, directions, zooms, strengths, opacities, phases, and clips against the
committed renderer. The batch also matches the old drawing order and egui's
final tessellated output exactly. Retained frames remain immutable, and the
selection/afterglow test checks the actual submitted geometry.

### Isolated allocation experiment

An ignored release benchmark renders 192 streams with rounded bends for 240
frames, excluding the first 20 frames from timing. Three rounds alternate the
order of the implementations. Each produces exactly 26,244,370 vertices across
all 240 frames. This is a synthetic CPU experiment, not application FPS.

| Median CPU time, range across three rounds | Committed renderer | Reused batch |
| --- | ---: | ---: |
| Mesh construction | 1.293–1.324 ms | 0.678–0.680 ms |
| Egui mesh processing | 4.166–4.231 ms | 0.223 ms |

Control runs show why both direct construction and reuse matter. Merging
already-built meshes moves copying into construction and gives little overall
benefit. Direct construction into a newly allocated batch still spends time
growing large buffers. Reusing that batch removes most of this cost. Disabling
egui's coarse bounds checks alone yields only a small change; production keeps
those checks enabled. Evidence: `geometry-controls.log`,
`geometry-batched.log`, `geometry-reuse.log`, and `geometry-final.log`.

Reproduce the experiment without a window or VMs:

```sh
cargo test --release -p vmctl-viz-vis profile_pulse_geometry -- --ignored --nocapture
```

### Full application replay

The application comparison uses the same 173 snapshots recorded from the
32-VM, 17-network `just traffic` workload. No VMs were reprovisioned for this
follow-up. The backend exposes the original manifest; capture responses replay
observed packets and timestamps. This isolates the renderer and is not a new
measurement of capture or guest performance.

Browser runs use Chrome 155 on the NVIDIA RTX 6000 Ada through ANGLE/OpenGL,
1500×960 at DPR 1, with Rust tracing disabled. Each view lasts 16 seconds after
a four-second capture warmup. Builds and other benchmarks were stopped during
the reported runs. Both final runs and both baseline runs have matching camera
states and draw-call counts (95, 96, and 31).

| Browser callback CPU time, range across two runs | Before median / p95 | Final median / p95 |
| --- | ---: | ---: |
| Fitted graph + flow log | 7.4–7.5 / 13.6–14.4 ms | 6.9–7.0 / 13.8–14.0 ms |
| Fitted graph + UDP search | 6.2 / 9.5–9.8 ms | 5.8–5.9 / 9.6–9.9 ms |
| Zoomed graph, log hidden | 3.8 / 4.4–5.4 ms | 3.8–3.9 / 5.4–5.8 ms |

The fitted and search medians improve modestly. Tail latency does not show a
consistent improvement, and zoom does not improve in these runs. Fitted-view
callbacks above 16.7 ms were 7 and 1 before, versus 7 and 3 after; the search and
zoom phases had none. Animation cadence remained about 16.7 ms median / 16.8 ms
p95. These are callback CPU/submission times, not GPU completion or end-to-end
input latency. Evidence: `before-1/`, `before-2/`, `final-1/`, and `final-2/`.
Intermediate experiments are retained separately and are not included in this
table.

Native captures use Vulkan on the same GPU, the same viewport, fresh application
settings, and the same recording through a local replay proxy. The first eight
seconds are excluded (2,852 baseline frames; 2,851 final frames).

| Native CPU scopes | Before median / p95 | Final median / p95 |
| --- | ---: | ---: |
| Traffic drawing | 1.09 / 2.22 ms | 0.64 / 2.90 ms |
| Complete egui UI pass | 3.05 / 4.99 ms | 2.50 / 5.48 ms |
| Tessellation | 1.19 / 4.55 ms | 0.78 / 3.61 ms |
| UI + tessellation, paired per frame | 4.36 / 8.96 ms | 3.29 / 8.03 ms |

The combined CPU median improves about 25%, and p95 about 10%. The combined
row pairs consecutive, non-overlapping UI and tessellation scopes before
computing percentiles; it does not add independent percentiles. Individual
stages do not all improve: traffic drawing and UI p95 increase. The largest
combined sample also increases from 13.14 to 15.16 ms, so occasional spikes
remain. These are instrumented CPU scopes, not presentation FPS. Reducing the
number of traced mesh scopes also reduces instrumentation overhead; the
uninstrumented isolated experiment and browser runs provide separate checks.

Egui's mesh scopes fall from about 149 to 3 per frame. The final trace records
no `traffic.new_mesh_buffer` fallback after warmup, confirming that the real
application reuses the buffer. The retained/cloned-frame regression test covers
the fallback's correctness. Evidence: `before-native/`, `final-native/`, their
`summary.json` and `combined.json` files, and `compare_native.py`.

The final workspace run passes **183 tests with three ignored**, using
`cargo test --workspace -- --test-threads=1`. Optimized native and Wasm builds,
formatting, and diff checks pass. Browser replay exercises capture display,
filtering, hiding the log, and zoom; native screenshots confirm the original
pulse appearance. All profiling backends and the replay proxy were stopped.
The existing four-VM tutorial was left running, and its manifest edit remains
untouched. These results describe the parked experiment, not the active code.

## Tail-latency investigation

The earlier callback timer omitted time between callbacks and could not
attribute the previously observed 50.8 ms callback. A focused capture uses the
committed browser build (`156c5e8`), the same real traffic recording and fitted
graph with flow log, and 56 seconds of Chrome timeline tracing. It records
absolute callback timestamps, WebGL buffer-upload duration/bytes, GPU-process
events, GC, compilation, and sampled CPU stacks. No product code changed for
this investigation. Evidence and the runnable capture/analysis scripts are in
`artifacts/traffic-spikes-2026-10-16/` (gitignored).

### Recurring pauses reproduce without the application

All six gaps over 30 ms between application callbacks overlap a GPU-process
`GLContextEGL::MakeCurrent` stall. Those stalls last 38.5–58.1 ms and recur
approximately every 10.24 seconds. The callback immediately preceding each gap
takes only 6.0–9.8 ms; the largest renderer-main-thread task during the measured
phase is 18.55 ms. Callback execution time alone therefore misses these pauses.

A separate 34-second control uses the same browser, GPU, viewport, tracing and
CPU sampling, but only changes a WebGL2 canvas's clear color every frame. It
loads no application, traffic, Wasm, or pulse geometry and uploads no buffers.
It reproduces three `MakeCurrent` stalls of 46.0, 48.0, and 61.1 ms at the same
approximately 10.24-second interval. All three callback gaps over 30 ms overlap
these stalls; its render callbacks take at most 0.2 ms.

| Measurement | Application, 56 seconds | Clear-color control, 34 seconds |
| --- | ---: | ---: |
| Callback count | 3,354 | 2,034 |
| Callback median / p95 | 7.3 / 14.1 ms | <0.1 / 0.1 ms |
| Browser cadence p99 / p99.9 / max | 16.8 / 50.0 / 50.1 ms | 16.8 / 33.3 / 50.0 ms |
| Actual callback-start gaps >30 ms | 6 | 3 |
| Gaps overlapping a graphics-context stall | 6 | 3 |

Browser cadence uses rAF-supplied timestamps; actual callback-start gaps use
`performance.now()`, so their individual durations differ. User-timing marks
align the callback clock with the trace clock. See each run's `analysis.json`,
`spike-frames.json`, `frames.json`, and `timeline.json`.

The control establishes that the application is not required to trigger these
recurring browser pauses on this machine. It localizes them to the graphics
context activation path; it does not identify the cause inside Chromium,
ANGLE, the NVIDIA driver, or the surrounding desktop. Both runs include
profiling, so instrumentation is also not excluded. This is not evidence that
native Vulkan has the same issue, nor does it explain every older outlier.

### Buffer submission is a separate application tail

Of 32 application callbacks over 16.7 ms, 30 spend more than 2 ms inside WebGL
buffer uploads. Total upload-call time per frame is 0.4 ms median, 5.7 ms p95,
and 10.2 ms maximum. The trace contains GPU-command `WaitForToken` waits up to
9.71 ms, including the slow uploads. Payload submitted per frame is about
3.32 MB median and 5.02 MB p95 across the whole UI. These measurements include
blocking inside the upload call and are not a measurement of GPU execution or
pure memory-copy cost.

The previous mesh candidate still regenerates and submits geometry every
frame, and its draw-call counts are unchanged. Further arithmetic tuning is
not supported as a remedy for either measured tail. A future application
experiment should isolate buffer submission and retained geometry, with
unchanged pulse vertices, appearance, and motion; reduced submission has not
yet been shown to remove the waits. The periodic context stall needs separate
graphics-stack investigation. At this stage, no tail-latency fix was established.

## Graphics-backend fix

Both observed symptoms disappear in the measured application run when Chrome
uses Vulkan for both ANGLE and its compositor instead of the OpenGL path.
The application keeps its committed
Glow renderer and original pulse geometry. No sampling, animation, density,
opacity, or resolution changes are involved. This is a browser graphics-backend
workaround for the tested Linux/NVIDIA configuration, not a driver repair or a
claim about other systems. Native Vulkan is unchanged.

Build, start the backend, and open the app with one command:

```sh
just web-vulkan
# Or open a particular stack:
just web-vulkan /path/to/vm.yaml
```

The launcher reads the backend's printed Launcher URL and passes it to Chrome
automatically. It starts Chrome with `--use-angle=vulkan` and
`--enable-features=Vulkan,VulkanFromANGLE`, with a dedicated profile
under `${XDG_CACHE_HOME:-$HOME/.cache}/vmctl-viz/chromium-vulkan`. It does not
change the normal browser's settings or reuse its running process. Use
`--browser chromium` to select another Chromium executable. Stack paths and
backend flags are forwarded as with `just web`. Keep the terminal running;
Ctrl+C stops the owned processes and leaves deployed VMs running. The profiling
script also accepts `--angle vulkan` for this complete configuration, and now records
callback timestamps, p99, and p99.9. It rejects captures with WebGL context loss.

### Controls and confirmation

The clear-color control still showed 33–50 ms cadence gaps with tracing and CPU
sampling disabled. Selecting ANGLE/Vulkan instead produced no cadence gaps over
25 ms and no long graphics-context activations in a 34-second traced control.
The renderer string confirmed hardware Vulkan on the NVIDIA RTX 6000 Ada,
driver 580.167.08, Chrome 155.

A four-way application comparison varied the app renderer and ANGLE backend,
using the same pulse candidate and traffic recording in all four 36-second
runs. Batching uploads via eframe's Wgpu renderer did not fix OpenGL: upload-call
time still reached 9.5 ms and three context stalls remained. Glow on Vulkan had
no long context stalls, no callback-start gaps over 30 ms, no GPU-command waits,
and maximum upload time of 1.2 ms. Wgpu on Vulkan also removed the long context
stalls, but did not improve callback p95 over Glow. The migration was reverted;
it added about 1.9 MiB to the Wasm asset and was unnecessary for this fix.

Idle and visual validation then caught context loss with the ANGLE-only Vulkan
configuration. Enabling the Vulkan compositor and `VulkanFromANGLE` fixed that
failure in the idle control. The launch recipe includes both flags; the
ANGLE-only timing results are preliminary and do not establish a usable fix.

The final confirmation returned to the committed `156c5e8` application build,
without the uncommitted mesh experiment. It replays the same real 32-VM,
17-network traffic recording for 56 seconds, with a four-second capture warmup,
fitted graph and flow log, 1500×960 viewport, and the same tracing/sampling as
the earlier baseline. It uses the complete launch configuration, with no
SwiftShader opt-in, and confirms hardware Vulkan and zero context-loss events.
These are separate runs, not lockstep identical frames.

| Committed app, 56-second captures | ANGLE/OpenGL | Vulkan for ANGLE + compositor |
| --- | ---: | ---: |
| Rendered callbacks | 3,354 | 3,366 |
| Callback median / p95 / p99 | 7.3 / 14.1 / 16.7 ms | 6.7 / 9.0 / 10.8 ms |
| Callback maximum | 18.2 ms | 14.7 ms |
| Callbacks over 16.7 ms | 32 | 0 |
| Browser cadence p99.9 / maximum | 50.0 / 50.1 ms | 16.8 / 16.8 ms |
| Callback-start gaps over 30 ms | 6 | 0 |
| Context activations over 20 ms | 6 | 0 |
| Upload-call time p95 / maximum | 5.7 / 10.2 ms | 1.0 / 4.6 ms |
| GPU-command wait maximum | 9.71 ms | No waits recorded |

Submission volume remains approximately 3.3 MB median / 5.0 MB p95 per frame.
Reducing that volume was not necessary to remove the measured waits. The
backend comparison localizes both symptoms to the OpenGL graphics path on this
system; it does not identify the defect inside Chromium, ANGLE, or the NVIDIA
driver. Zero observed stalls is limited to these capture windows, not a
guarantee of zero future stalls or end-to-end input latency.

Evidence: `artifacts/traffic-spikes-2026-10-16/baseline/` and
`artifacts/traffic-fixes-2026-10-16/final-vulkan/`. The latter parent directory
also holds the controls, four-way comparison, capture scripts, and analysis.

### Visual and launch validation

The visual fixture holds rates from two consecutive real snapshots and advances
the application clock in fixed frame steps. It compares two distinct animation
phases and a zoomed view across OpenGL and the complete Vulkan configuration.
Captures read the canvas immediately after drawing. Separate checks confirm
that the pulses moved and that zoom actually changed the view.

Across each 451,950-pixel topology viewport, 399–489 pixels differ between the
backends, with a maximum difference of two 8-bit levels in any color channel.
At least 99.89% of pixels are identical, and no pixel differs by more than 2/255.
Both graphics contexts remain healthy. The ordinary idle control also retains
visible UI and a healthy context across four captures over eight seconds.
Evidence: `visual-comparison.json`, `visual-*-context.json`, `visual-*.png`, and
`idle-vulkan.json` in the fixes artifact directory.

All 12 web runner process tests pass, covering automatic URL handoff, both
graphics flags, paths containing spaces, custom browsers, startup failures,
existing browser handoff, and signal cleanup. A real `just web-vulkan` smoke run
also builds the optimized app, launches headless Chrome with both Vulkan flags,
checks the served UI and authenticated API, and verifies backend shutdown on
Ctrl+C. JavaScript/Python syntax checks, Rust formatting, and `git diff --check`
pass. No production Rust changes remain
after parking the mesh experiment, and no new VMs were provisioned.
