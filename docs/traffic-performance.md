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
trunk build --release --features profile --dist artifacts/traffic-site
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
