#!/usr/bin/env python3
# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright>=1.64,<2"]
# ///
"""Profile real pan/zoom on the NICo/DPF example.

Run `uv run scripts/profile_web.py --url http://127.0.0.1:8080/`.
Measures app animation callbacks (CPU submission, not GPU completion), saves a
Chrome CPU profile and screenshots, and counts texture uploads during zoom.
Use the same browser, build profile and viewport for before/after comparisons.
"""

import argparse
import json
from collections import Counter, defaultdict
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from itertools import pairwise
from pathlib import Path
from threading import Thread

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--url", default="http://127.0.0.1:8080/")
parser.add_argument("--dist", type=Path, help="Serve a saved build instead of --url")
parser.add_argument("--browser", help="Path to an installed Chromium")
parser.add_argument("--out", type=Path, default=ROOT / "artifacts/performance")
parser.add_argument(
    "--profile",
    action="store_true",
    help="Collect Rust scopes from a --features profile build",
)
parser.add_argument(
    "--headed",
    action="store_true",
    help="Use this desktop/display instead of headless Chromium",
)
parser.add_argument(
    "--software",
    action="store_true",
    help="Force SwiftShader for a controlled software-rendering comparison",
)
args = parser.parse_args()
args.out.mkdir(parents=True, exist_ok=True)


class QuietHandler(SimpleHTTPRequestHandler):
    def log_message(self, *_args):
        pass


server = None
if args.dist:
    server = ThreadingHTTPServer(
        ("127.0.0.1", 0), partial(QuietHandler, directory=args.dist.resolve())
    )
    Thread(target=server.serve_forever, daemon=True).start()
    args.url = f"http://127.0.0.1:{server.server_port}/"

with sync_playwright() as p:
    browser = p.chromium.launch(
        executable_path=args.browser,
        headless=not args.headed,
        args=["--enable-unsafe-swiftshader"]
        + (["--use-angle=swiftshader"] if args.software else []),
    )
    page = browser.new_page(viewport={"width": 1500, "height": 960})
    errors = []
    navigations = []
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.on(
        "framenavigated",
        lambda frame: (
            navigations.append(frame.url) if frame == page.main_frame else None
        ),
    )
    page.add_init_script("""(() => {
        const raf = window.requestAnimationFrame.bind(window);
        window.graphPerf = {frames: [], cadence: [], uploads: 0, draws: 0,
            getErrors: 0, getErrorMs: 0, phase: '', raf, renderer: null};
        let lastTick;
        function tick(time) {
            if (graphPerf.phase && lastTick) graphPerf.cadence.push({
                phase: graphPerf.phase, ms: time - lastTick
            });
            lastTick = time;
            raf(tick);
        }
        raf(tick);
        window.requestAnimationFrame = callback => raf(time => {
            const draws = graphPerf.draws, errors = graphPerf.getErrors;
            const errorMs = graphPerf.getErrorMs;
            const start = performance.now();
            callback(time);
            if (graphPerf.phase) graphPerf.frames.push({
                phase: graphPerf.phase, ms: performance.now() - start,
                rendered: graphPerf.draws > draws, drawCalls: graphPerf.draws - draws,
                getErrors: graphPerf.getErrors - errors,
                getErrorMs: graphPerf.getErrorMs - errorMs
            });
        });
        for (const type of [WebGLRenderingContext, WebGL2RenderingContext]) {
            for (const name of ['texImage2D', 'texSubImage2D', 'drawElements', 'getError']) {
                const original = type.prototype[name];
                type.prototype[name] = function(...args) {
                    if (name === 'drawElements') {
                        graphPerf.draws++;
                        if (!graphPerf.renderer) {
                            const ext = this.getExtension('WEBGL_debug_renderer_info');
                            graphPerf.renderer = ext ? this.getParameter(ext.UNMASKED_RENDERER_WEBGL) : this.getParameter(this.RENDERER);
                        }
                    } else if (graphPerf.phase && name !== 'getError') graphPerf.uploads++;
                    if (name === 'getError' && graphPerf.phase) {
                        const start = performance.now();
                        const result = original.apply(this, args);
                        graphPerf.getErrors++;
                        graphPerf.getErrorMs += performance.now() - start;
                        return result;
                    }
                    return original.apply(this, args);
                };
            }
        }
    })();""")
    page.goto(
        args.url
        + ("&" if "?" in args.url else "?")
        + "editor"
        + ("&profile" if args.profile else "")
    )
    page.bring_to_front()
    page.wait_for_selector("#loading", state="detached")
    page.wait_for_timeout(500)
    page.mouse.click(338, 33)  # Close the offline connection dialog.
    page.mouse.click(1062, 722)  # Hide activity panel so gestures stay in the graph.
    page.wait_for_timeout(300)
    data = page.evaluate_handle(
        """text => {
            const data = new DataTransfer();
            data.items.add(new File([text], 'nico-dpf.yaml', {type: 'application/yaml'}));
            return data;
        }""",
        (ROOT / "tests/fixtures/large-topology.yaml").read_text(),
    )
    page.dispatch_event("#vmctl-canvas", "drop", {"dataTransfer": data})
    page.wait_for_timeout(1000)
    with page.expect_download() as downloaded:
        page.mouse.click(1190, 23)  # Topology JSON.
    downloaded.value.save_as(args.out / "topology.json")
    topology = json.loads((args.out / "topology.json").read_text())
    assert topology["name"] == "nico-local-dpf"
    assert len(topology["nodes"]) == 63 and len(topology["edges"]) == 80
    page.screenshot(path=str(args.out / "fit.png"))
    cdp = page.context.new_cdp_session(page)
    cdp.send("Profiler.enable")
    cdp.send("Profiler.setSamplingInterval", {"interval": 1000})
    cdp.send("Profiler.start")
    # Native Playwright mouse events exercise the actual browser input path.
    # Start on empty canvas below/right of the fitted topology.
    page.mouse.move(1000, 700)
    if args.profile:
        assert page.evaluate("!!window.vmctlProfile"), "Build with --features profile"
        page.evaluate("vmctlProfile.take()")
    phases = []

    def phase(name):
        start = page.evaluate(
            "name => { graphPerf.phase = name; return performance.now(); }", name
        )
        phases.append((name, start))

    phase("pan-fit")
    page.mouse.down()
    for i in range(90):
        page.mouse.move(1000 + (i % 30) * 2, 700 + (i % 20))
        page.wait_for_timeout(16)
    page.mouse.up()
    # Stay well inside the graph; the toolbar boundary can steal wheel input.
    page.mouse.move(660, 400)
    phase("zoom")
    for i in range(90):
        page.mouse.move(660 + i % 2, 400)
        page.mouse.wheel(0, -20)
        page.wait_for_timeout(16)
    page.wait_for_timeout(500)
    page.screenshot(path=str(args.out / "zoom.png"))
    phase("pan-zoomed")
    page.mouse.move(1000, 700)
    page.mouse.down()
    for i in range(90):
        page.mouse.move(1000 + (i % 30) * 2, 700 + (i % 20))
        page.wait_for_timeout(16)
    page.mouse.up()
    phase("")
    profile = cdp.send("Profiler.stop")["profile"]
    (args.out / "cpu.cpuprofile").write_text(json.dumps(profile))
    raw = page.evaluate(
        "({frames: graphPerf.frames, cadence: graphPerf.cadence, uploads: graphPerf.uploads})"
    )
    summary = {
        "texture_uploads": raw["uploads"],
        "errors": errors,
        "environment": page.evaluate(
            "({renderer: graphPerf.renderer, userAgent: navigator.userAgent, dpr: devicePixelRatio, width: innerWidth, height: innerHeight})"
        ),
        "headed": args.headed,
        "rust_instrumentation": args.profile,
    }

    def stats(values):
        values = sorted(values)
        return {
            "frames": len(values),
            "median_ms": values[len(values) // 2] if values else 0,
            "p95_ms": values[min(len(values) - 1, int(len(values) * 0.95))]
            if values
            else 0,
            "max_ms": max(values, default=0),
            "over_16ms": sum(v > 16.7 for v in values),
            "over_25ms": sum(v > 25 for v in values),
        }

    for name in ["pan-fit", "zoom", "pan-zoomed"]:
        # Identify actual rendering by draw calls, not an arbitrary CPU-time cutoff.
        frames = [f for f in raw["frames"] if f["phase"] == name and f["rendered"]]
        assert frames, f"No graph frames rendered during {name}"
        summary[name] = stats([f["ms"] for f in frames])
        summary[name]["draw_calls_per_frame"] = sum(
            f["drawCalls"] for f in frames
        ) / len(frames)
        summary[name]["get_error_calls"] = sum(f["getErrors"] for f in frames)
        summary[name]["get_error_total_ms"] = sum(f["getErrorMs"] for f in frames)
        summary[name]["raf_cadence"] = stats(
            [f["ms"] for f in raw["cadence"] if f["phase"] == name]
        )
    if args.profile:
        capture = page.evaluate("vmctlProfile.take()")
        (args.out / "rust-scopes.json").write_text(json.dumps(capture))
        assert capture["scopes"], "No Rust profiling scopes were captured"
        assert not capture["dropped"], (
            "Rust scope capture overflowed; shorten the recording"
        )
        trace = [
            {
                "name": s["name"],
                "ph": "X",
                "pid": 1,
                "tid": 1,
                "ts": s["startTime"] * 1000,
                "dur": s["duration"] * 1000,
            }
            for s in capture["scopes"]
        ]
        (args.out / "rust-trace.json").write_text(json.dumps({"traceEvents": trace}))
        summary["rust_scopes"] = {}
        for (name, start), (_, end) in pairwise(phases):
            grouped = defaultdict(list)
            for scope in capture["scopes"]:
                if start <= scope["startTime"] < end:
                    grouped[scope["name"]].append(scope["duration"])
            summary["rust_scopes"][name] = sorted(
                [
                    {
                        "name": scope,
                        "calls": len(values),
                        "total_ms": sum(values),
                        "per_rendered_frame_ms": sum(values) / summary[name]["frames"],
                    }
                    for scope, values in grouped.items()
                ],
                key=lambda s: -s["total_ms"],
            )[:35]
    nodes = {n["id"]: n for n in profile["nodes"]}
    samples = Counter(profile.get("samples", []))
    summary["hot_functions"] = [
        {"function": nodes[n]["callFrame"]["functionName"], "samples": count}
        for n, count in samples.most_common(20)
    ]
    (args.out / "frames.json").write_text(json.dumps(raw, indent=2))
    (args.out / "summary.json").write_text(json.dumps(summary, indent=2))
    print(json.dumps(summary, indent=2))
    assert not errors, errors
    assert len(navigations) == 1, (
        "App reloaded during profiling; use --dist with a saved build"
    )
    browser.close()
if server:
    server.shutdown()
    server.server_close()
