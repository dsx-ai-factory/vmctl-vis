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
from collections import Counter
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--url", default="http://127.0.0.1:8080/")
parser.add_argument("--dist", type=Path, help="Serve a saved build instead of --url")
parser.add_argument("--browser", help="Path to an installed Chromium")
parser.add_argument("--out", type=Path, default=ROOT / "artifacts/performance")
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
        executable_path=args.browser, args=["--enable-unsafe-swiftshader"]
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
        window.graphPerf = {frames: [], uploads: 0, phase: '', raf};
        window.requestAnimationFrame = callback => raf(time => {
            const start = performance.now();
            callback(time);
            if (graphPerf.phase) graphPerf.frames.push({
                phase: graphPerf.phase, ms: performance.now() - start
            });
        });
        for (const type of [WebGLRenderingContext, WebGL2RenderingContext]) {
            for (const name of ['texImage2D', 'texSubImage2D']) {
                const original = type.prototype[name];
                type.prototype[name] = function(...args) {
                    if (graphPerf.phase) graphPerf.uploads++;
                    return original.apply(this, args);
                };
            }
        }
    })();""")
    page.goto(args.url + ("&" if "?" in args.url else "?") + "editor")
    page.wait_for_selector("#loading", state="detached")
    page.wait_for_timeout(500)
    data = page.evaluate_handle(
        """text => {
            const data = new DataTransfer();
            data.items.add(new File([text], 'nico-dpf.yaml', {type: 'application/yaml'}));
            return data;
        }""",
        (ROOT / "examples/nico-netris/nico-dpf.yaml").read_text(),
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
    page.evaluate("graphPerf.phase = 'pan-fit'")
    page.mouse.down()
    for i in range(90):
        page.mouse.move(1000 + (i % 30) * 2, 700 + (i % 20))
        page.wait_for_timeout(16)
    page.mouse.up()
    # Anchor over the TOR card after the pan so its label remains visible even
    # at high zoom (fixed viewport, as in check_web.py).
    page.mouse.move(660, 172)
    page.evaluate("graphPerf.phase = 'zoom'")
    for _ in range(90):
        page.mouse.wheel(0, -20)
        page.wait_for_timeout(16)
    page.wait_for_timeout(500)
    page.screenshot(path=str(args.out / "zoom.png"))
    page.evaluate("graphPerf.phase = 'pan-zoomed'")
    page.mouse.move(1000, 700)
    page.mouse.down()
    for i in range(90):
        page.mouse.move(1000 + (i % 30) * 2, 700 + (i % 20))
        page.wait_for_timeout(16)
    page.mouse.up()
    page.evaluate("graphPerf.phase = ''")
    profile = cdp.send("Profiler.stop")["profile"]
    (args.out / "cpu.cpuprofile").write_text(json.dumps(profile))
    raw = page.evaluate("({frames: graphPerf.frames, uploads: graphPerf.uploads})")
    summary = {"texture_uploads": raw["uploads"], "errors": errors}
    for phase in ["pan-fit", "zoom", "pan-zoomed"]:
        # Eframe schedules some callbacks without rendering. Include all callbacks
        # in raw output, report nontrivial callbacks to avoid idle-sample bias.
        values = sorted(
            f["ms"] for f in raw["frames"] if f["phase"] == phase and f["ms"] > 1
        )
        summary[phase] = {
            "frames": len(values),
            "median_ms": values[len(values) // 2] if values else 0,
            "p95_ms": values[min(len(values) - 1, int(len(values) * 0.95))]
            if values
            else 0,
            "max_ms": max(values, default=0),
            "over_16ms": sum(v > 16.7 for v in values),
        }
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
