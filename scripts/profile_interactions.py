#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

# /// script
# requires-python = ">=3.11"
# dependencies = ["playwright>=1.64.1,<2", "pillow>=13,<14"]
# ///
"""Bounded, offline interaction audit for the actual packaged canvas editor.

Each case opens a fresh browser/document. Callback timings measure the app's
requestAnimationFrame callback, including graphics submission, rather than FPS.
A parent watchdog terminates only its own worker process group on timeout.
Use a frozen --dist and identical manifests/steps for before/after comparisons.
"""
import argparse
from collections import Counter
from functools import partial
import hashlib
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from io import BytesIO
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
from threading import Thread
import time

ROOT = Path(__file__).resolve().parents[1]
CASES = (
    "navigation", "resource-scroll", "properties-scroll", "properties-filter",
    "reference-options", "tor-properties", "edit-undo", "highlight", "focus-popup", "focus-regex",
    "focus-isolate", "focus-inverse", "multi-select", "card-drag", "resize",
    "dock-resize", "group-drag", "group-columns", "buses", "all-networks", "dependencies",
    "resource-visibility", "link-visibility", "yaml-preview", "buses-focus-hide",
    "buses-network-hide",
)


def stats(values):
    values = sorted(values)
    if not values:
        return {"samples": 0}
    return {"samples": len(values), "median_ms": values[len(values) // 2],
            "p95_ms": values[min(len(values) - 1, int(len(values) * .95))],
            "max_ms": values[-1]}


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--dist", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--cases", default=",".join(CASES))
    parser.add_argument("--steps", type=int, default=20)
    parser.add_argument("--deadline", type=int, default=60)
    parser.add_argument("--browser", default="/usr/bin/google-chrome")
    parser.add_argument("--headless", action="store_true")
    parser.add_argument("--profile", action="store_true", help="Collect Rust scopes separately from timing runs")
    parser.add_argument("--worker", choices=CASES, help=argparse.SUPPRESS)
    return parser.parse_args()


class Quiet(SimpleHTTPRequestHandler):
    def log_message(self, *_args):
        pass


def run_case(args):
    from PIL import Image, __version__ as pillow_version
    from playwright.sync_api import sync_playwright

    out = args.out
    out.mkdir(parents=True, exist_ok=True)
    server = ThreadingHTTPServer(("127.0.0.1", 0), partial(Quiet, directory=str(args.dist.resolve())))
    Thread(target=server.serve_forever, daemon=True).start()
    origin = f"http://127.0.0.1:{server.server_port}"
    summary = {"case": args.worker, "manifest": str(args.manifest.resolve()),
               "fixture_sha256": hashlib.sha256(args.manifest.read_bytes()).hexdigest(),
               "steps": args.steps, "phases": {}, "assertions": [], "actions": [],
               "headed": not args.headless, "pillow_version": pillow_version, "profile": args.profile, "status": "running"}
    errors, rejected, captures = [], [], []
    try:
        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(executable_path=args.browser,
                headless=args.headless, args=["--enable-unsafe-swiftshader"])
            summary["browser_version"] = browser.version
            summary["distribution"] = str(args.dist.resolve())
            page = browser.new_page(viewport={"width": 1500, "height": 960},
                                    device_scale_factor=1, accept_downloads=True)
            page.set_default_timeout(15000)
            page.on("pageerror", lambda error: errors.append(str(error)))

            def gate(route):
                request = route.request
                if request.method == "GET" and request.url == origin + "/api/snapshot":
                    route.fulfill(json={
                        "observed_at": 0, "age_seconds": 0, "stacks": [], "warnings": [],
                    })
                elif request.method == "GET" and request.url.startswith(origin + "/") and "/api/" not in request.url:
                    route.continue_()
                else:
                    rejected.append({"url": request.url, "method": request.method})
                    route.abort()
            page.route("**/*", gate)
            page.add_init_script(path=ROOT / "scripts/profile_frames.js")
            if args.profile:
                page.add_init_script("""(() => {
                    window.auditGl = {calls: [], dropped: 0};
                    for (const type of [WebGLRenderingContext, WebGL2RenderingContext]) {
                        for (const name of ['bufferData', 'bufferSubData']) {
                            const original = type.prototype[name];
                            if (!original || original.auditWrapped) continue;
                            const wrapped = function(...args) {
                                const start = performance.now();
                                const result = original.apply(this, args);
                                const duration = performance.now() - start;
                                if (graphPerf.phase) {
                                    const source = args[name === 'bufferData' ? 1 : 2];
                                    const bytes = typeof source === 'number' ? source : source?.byteLength;
                                    if (auditGl.calls.length < 100000) auditGl.calls.push({
                                        phase: graphPerf.phase, name, start, duration, bytes});
                                    else auditGl.dropped++;
                                }
                                return result;
                            };
                            wrapped.auditWrapped = true;
                            type.prototype[name] = wrapped;
                        }
                    }
                })();""")
            page.add_init_script("""window.auditLoad={};
                const original=Blob.prototype.arrayBuffer;
                Blob.prototype.arrayBuffer=function(...args){return original.apply(this,args).then(value=>{auditLoad.readEnd=performance.now();return value;});};
                const read=FileReader.prototype.readAsArrayBuffer;
                FileReader.prototype.readAsArrayBuffer=function(...args){this.addEventListener('load',()=>auditLoad.readEnd=performance.now(),{once:true});return read.apply(this,args);};
            """)
            page.goto(origin + "/?editor" + ("&profile" if args.profile else ""))
            page.wait_for_selector("#loading", state="detached")
            page.wait_for_timeout(200)
            data = page.evaluate_handle("""([name,text])=>{
                const data=new DataTransfer();data.items.add(new File([text],name,{type:'application/yaml'}));return data;
            }""", [args.manifest.name, args.manifest.read_text()])
            page.evaluate("()=>{graphPerf.phase='load';auditLoad.start=performance.now();}")
            page.dispatch_event("#vmctl-canvas", "drop", {"dataTransfer": data})
            page.wait_for_function("auditLoad.readEnd && graphPerf.frames.filter(f=>f.rendered && f.start>=auditLoad.readEnd).length>=2")
            summary["load"] = page.evaluate("()=>({file:auditLoad,frames:graphPerf.frames.filter(f=>f.phase==='load')})")
            page.evaluate("()=>graphPerf.phase=''")

            def settle():
                page.evaluate("() => new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))")

            def click(x, y):
                page.mouse.click(x, y)
                settle()

            def text_at(x, y, value):
                click(x, y)
                page.keyboard.press("Control+a")
                page.keyboard.insert_text(value)
                settle()

            def number_at(x, y, value):
                page.mouse.dblclick(x, y)
                page.keyboard.press("Control+a")
                page.keyboard.insert_text(value)
                page.keyboard.press("Enter")
                settle()

            def shot(name):
                page.screenshot(path=str(out / (name + ".png")))

            def download(name):
                click(80, 20)
                with page.expect_download() as pending:
                    page.mouse.click(130, 170)
                pending.value.save_as(out / name)
                settle()
                return json.loads((out / name).read_text())

            shot("loaded")
            initial = download("before.json")
            assert initial.get("source") == args.manifest.name, "Dropped document has not been applied"
            assert initial["nodes"], "Audit requires a nonempty topology"
            summary["assertions"].append("exported source matches dropped fixture")
            summary.update(nodes=len(initial["nodes"]), edges=len(initial["edges"]), stack=initial["name"])
            click(326, 90)
            shot("before")
            cdp = page.context.new_cdp_session(page)
            cdp.send("Profiler.enable")
            cdp.send("Profiler.setSamplingInterval", {"interval": 1000})
            cdp.send("Profiler.start")

            def measure(name, action):
                summary["actions"].append(name)
                (out / "progress.json").write_text(json.dumps(summary, indent=2))
                if args.profile:
                    page.evaluate("""() => {
                        vmctlProfile.take();
                        window.auditScopes = {scopes: [], dropped: 0, observed: 0};
                        window.auditDrain = () => {
                            const capture = vmctlProfile.take();
                            auditScopes.dropped += capture.dropped;
                            auditScopes.observed += capture.scopes.length;
                            for (const scope of capture.scopes) {
                                // Keep named application scopes; egui emits many per-widget scopes.
                                if (!scope.name.includes('vmctl_vis_')) continue;
                                if (auditScopes.scopes.length < 500000) auditScopes.scopes.push(scope);
                                else auditScopes.dropped++;
                            }
                        };
                        window.auditScopeTimer = setInterval(auditDrain, 25);
                    }""")
                browser_start = page.evaluate("name=>{graphPerf.phase=name;return performance.now();}", name)
                started = time.monotonic()
                action()
                settle()
                wall = (time.monotonic() - started) * 1000
                browser_end = page.evaluate("()=>{graphPerf.phase='';return performance.now();}")
                summary["phases"][name] = {"interaction_wall_ms": wall, "browser_start_ms": browser_start, "browser_end_ms": browser_end}
                if args.profile:
                    capture = page.evaluate("() => {clearInterval(auditScopeTimer); auditDrain(); return auditScopes;}")
                    captures.append({"phase": name, **capture})
                    (out / "rust-scopes.json").write_text(json.dumps(captures))
                    assert capture["scopes"] and not capture["dropped"], "Rust scope collector empty or overflowed"
                    if name.endswith("-pan"):
                        assert not any('"graph.scene.rebuild"' in scope["name"]
                                       or '"graph.sync.rebuild"' in scope["name"]
                                       for scope in capture["scopes"]), "Camera pan changed graph layout"

            def redraw(x=702, y=410):
                for index in range(args.steps):
                    page.mouse.move(x + index % 2, y + index % 3)
                    page.wait_for_timeout(16)

            def scroll(x, y, dy=240):
                page.mouse.move(x, y)
                for _ in range(args.steps):
                    page.mouse.wheel(0, dy)
                    page.wait_for_timeout(16)

            def select_vm():
                click(100, 232)

            def focus_popup():
                click(570, 120)

            def regex(value):
                focus_popup()
                text_at(660, 262, value)

            def pan(origin=None):
                image = Image.open(BytesIO(page.screenshot())).convert("RGB")
                candidates = [(x, y) for y in range(620, 180, -20) for x in range(1020, 340, -20)]
                def background(x, y):
                    pixels = list(image.crop((x - 8, y - 8, x + 50, y + 35)).get_flattened_data())
                    # Unselected cards can have the same fill as the canvas.
                    # Require visible brown grid dots as well as empty space.
                    return (sum(all(abs(channel - 40) <= 1 for channel in pixel)
                                for pixel in pixels) >= len(pixels) * .98
                            and sum(42 <= b <= g <= r <= 60 and r - b >= 3
                                    for r, g, b in pixels) >= 2)
                point = origin or next(((x, y) for x, y in candidates if background(x, y)), None)
                if point is None:
                    raise AssertionError("No verified background patch for camera pan")
                x, y = point
                summary.setdefault("pan_origins", []).append({"phase": summary["actions"][-1], "x": x, "y": y})
                page.mouse.move(x, y); page.mouse.down()
                for index in range(args.steps):
                    page.mouse.move(x + (index % 20) * 2, y + index % 15)
                    page.wait_for_timeout(16)
                page.mouse.up()
                settle()
                after = Image.open(BytesIO(page.screenshot())).convert("RGB")
                title = (1110, 75, 1460, 115)
                assert image.crop(title).tobytes() == after.crop(title).tobytes(), "Camera pan changed selection"

            def drag(x, y, dx=100, dy=0):
                page.mouse.move(x, y); page.mouse.down()
                for index in range(args.steps):
                    fraction = (index + 1) / args.steps
                    page.mouse.move(x + fraction * dx, y + fraction * dy)
                    page.wait_for_timeout(16)
                page.mouse.up()

            case = args.worker
            if case == "navigation":
                measure("fit-pan", pan)
                click(326, 90)
                measure("zoom", lambda: scroll(702, 410, -50))
                measure("visible-pan", pan)
                select_vm()
                shot("selected-before-pan")
                # This fixture's selected DPU is centered; the left canvas strip
                # contains only click-only cables. Blank card interiors and
                # device margins cannot reliably be distinguished by fill color.
                measure("selected-pan", lambda: pan((350, 400)))
            elif case == "resource-scroll":
                measure("resources-scroll", lambda: scroll(150, 600, 700))
                measure("resources-scroll-back", lambda: scroll(150, 600, -700))
            elif case == "properties-scroll":
                measure("select-vm", select_vm)
                measure("properties-scroll", lambda: scroll(1310, 700, 300))
                measure("properties-scroll-back", lambda: scroll(1310, 700, -300))
            elif case == "properties-filter":
                select_vm()
                measure("property-filter", lambda: text_at(1260, 128, "network"))
                measure("property-filter-steady", lambda: redraw(1300, 500))
            elif case == "reference-options":
                select_vm()
                measure("reference-open", lambda: click(1470, 603))
                shot("reference-open")
                measure("reference-scroll", lambda: scroll(1410, 700, 240))
            elif case == "tor-properties":
                vms = sorted(node["name"] for node in initial["nodes"] if node["id"].startswith("vm:"))
                index = next(i for i, name in enumerate(vms) if name.endswith("-tor1"))
                page.mouse.move(150, 500)
                page.mouse.wheel(0, index * 24)
                page.wait_for_timeout(1000)
                shot("tor-resource-position")
                measure("select-tor", lambda: click(120, 232))
                shot("tor-selected")
                measure("tor-nic-open", lambda: click(1210, 471))
                measure("tor-nic-expand-all", lambda: click(1230, 497))
                shot("tor-nics-open")
                measure("tor-nic-scroll", lambda: scroll(1310, 700, 600))
                shot("tor-scrolled")
                measure("tor-nic-scroll-back", lambda: scroll(1310, 700, -600))
            elif case == "edit-undo":
                # Stack name is a simple local edit, confirmed through real JSON downloads.
                name = initial["name"] + "-audit"
                measure("edit-name", lambda: text_at(1330, 180, name))
                page.keyboard.press("Tab"); settle()
                edited = download("edited.json")
                assert edited["name"] == name
                summary["assertions"].append("edited name reflected in exported topology")
                measure("undo", lambda: page.keyboard.press("Control+z"))
                undone = download("undone.json")
                assert undone == initial
                measure("redo", lambda: page.keyboard.press("Control+y"))
                assert download("redone.json") == edited
                measure("restore", lambda: page.keyboard.press("Control+z"))
                summary["assertions"].append("undo and redo preserve all resources and edges")
            elif case == "highlight":
                measure("highlight", lambda: text_at(410, 120, "dpu"))
                measure("highlight-pan", pan)
            elif case == "focus-popup":
                measure("focus-open", focus_popup)
                shot("focus-open")
                measure("focus-checklist-scroll", lambda: scroll(685, 500, 350))
            elif case in ("focus-regex", "focus-isolate", "focus-inverse"):
                measure("regex-valid", lambda: regex(r"(?:dpu|host)-[1-9]$"))
                shot("regex-valid")
                if case == "focus-regex":
                    measure("regex-invalid", lambda: text_at(660, 262, "["))
                    shot("regex-invalid")
                    measure("regex-recover", lambda: text_at(660, 262, r"dpu-1$"))
                elif case == "focus-isolate":
                    measure("isolate", lambda: click(675, 181))
                else:
                    measure("inverse", lambda: click(543, 152))
                    measure("inverse-hide", lambda: click(675, 181))
                shot("focus-active")
                click(1040, 120)
                measure("focus-steady", redraw)
            elif case == "multi-select":
                select_vm()
                page.keyboard.down("Control")
                measure("multi-select", lambda: click(700, 620))
                page.keyboard.up("Control")
                measure("multi-selected-steady", redraw)
            elif case == "card-drag":
                select_vm()
                measure("card-drag", lambda: drag(702, 410, 90, 30))
                measure("after-card-drag", redraw)
            elif case == "group-drag":
                select_vm()
                shot("group-before")
                measure("group-drag", lambda: drag(560, 310, 100, 25))
                measure("after-group-drag", redraw)
            elif case == "resize":
                for width, height in [(1300, 850), (1800, 1100), (1500, 960)]:
                    measure(f"resize-{width}", lambda w=width, h=height: (page.set_viewport_size({"width": w, "height": h}), page.wait_for_timeout(100)))
                    measure(f"resize-{width}-steady", redraw)
            elif case == "dock-resize":
                measure("resize-resources", lambda: drag(299, 450, 120))
                measure("resize-properties", lambda: drag(1102, 450, -100))
                measure("dock-steady", redraw)
            elif case == "group-columns":
                for columns in (1, 6, 12, 3):
                    measure(f"columns-{columns}", lambda value=columns: number_at(925, 90, str(value)))
                    page.keyboard.press("Enter"); settle()
                    shot(f"columns-{columns}")
                    measure(f"columns-{columns}-steady", redraw)
            elif case in ("buses", "all-networks"):
                measure("bus-menu", lambda: click(727, 90))
                measure("bus-layout", lambda: click(727, 145))
                shot("buses")
                if case == "all-networks":
                    measure("all-networks", lambda: click(988, 90))
                measure("bus-pan", pan)
            elif case == "dependencies":
                measure("dependencies-on", lambda: click(960, 90))
                measure("dependencies-pan", pan)
                measure("dependencies-off", lambda: click(960, 90))
            elif case in ("resource-visibility", "link-visibility"):
                x = 240 if case == "resource-visibility" else 268
                measure("section-hide", lambda: click(x, 205))
                measure("section-hidden-steady", redraw)
                measure("section-show", lambda: click(x, 205))
            elif case in ("buses-focus-hide", "buses-network-hide"):
                click(727, 90)
                measure("bus-layout", lambda: click(727, 145))
                click(570, 152)
                pattern = r"^(dpu|host|data|fabric)" if case == "buses-network-hide" else r"(?:dpu|host)-[1-9]$"
                measure("bus-regex", lambda: text_at(660, 294, pattern))
                shot("bus-regex")
                measure("bus-isolate", lambda: click(675, 213))
                shot("bus-isolated")
                click(1040, 152)
                measure("bus-isolated-steady", redraw)
            elif case == "yaml-preview":
                measure("yaml-open", lambda: click(438, 54))
                measure("yaml-scroll", lambda: scroll(700, 500, 500))
                measure("yaml-steady", lambda: redraw(700, 500))

            page.evaluate("()=>graphPerf.phase=''")
            shot("after")
            profile = cdp.send("Profiler.stop")["profile"]
            (out / "cpu.cpuprofile").write_text(json.dumps(profile))
            raw = page.evaluate("({frames:graphPerf.frames,cadence:graphPerf.cadence,renderer:graphPerf.renderer,contextLosses:graphPerf.contextLosses})")
            (out / "frames.json").write_text(json.dumps(raw))
            if args.profile:
                (out / "rust-scopes.json").write_text(json.dumps(captures))
                gl_calls = page.evaluate("auditGl")
                (out / "gl-calls.json").write_text(json.dumps(gl_calls))
                assert not gl_calls["dropped"], "WebGL call collector overflowed"
                trace = [{"name": s["name"], "cat": c["phase"], "ph": "X", "pid": 1, "tid": 1,
                    "ts": s["startTime"] * 1000, "dur": s["duration"] * 1000}
                    for c in captures for s in c["scopes"]]
                (out / "rust-trace.json").write_text(json.dumps({"traceEvents": trace}))
            for name, phase in summary["phases"].items():
                phase["callback"] = stats([f["ms"] for f in raw["frames"] if f["phase"] == name and f["rendered"]])
                phase["raf_cadence"] = stats([f["ms"] for f in raw["cadence"] if f["phase"] == name])
                if args.profile:
                    phase["gl_upload_calls"] = stats([c["duration"] for c in gl_calls["calls"] if c["phase"] == name])
                    phase["gl_upload_per_frame"] = stats([sum(c["duration"] for c in gl_calls["calls"]
                        if c["phase"] == name and f["start"] <= c["start"] < f["end"])
                        for f in raw["frames"] if f["phase"] == name and f["rendered"]])
            summary["renderer"] = raw["renderer"]
            summary["context_losses"] = raw["contextLosses"]
            assert not raw["contextLosses"], "WebGL context lost during audit"
            functions = {node["id"]: node["callFrame"]["functionName"] for node in profile["nodes"]}
            summary["hot_functions"] = [{"function": functions[node], "samples": count}
                for node, count in Counter(profile.get("samples", [])).most_common(15)]
            # Panel/view/layout actions must not modify the document itself.
            final = download("after.json")
            assert final == initial, "View interaction changed exported document topology"
            summary["assertions"].append("final exported topology equals original")
            assert not errors, errors
            assert not rejected, rejected
            summary["status"] = "passed"
            browser.close()
    except Exception as error:
        summary["status"] = "failed"
        summary["error"] = f"{type(error).__name__}: {error}"
        try:
            page.screenshot(path=str(out / "failure.png"), timeout=2000)
        except Exception:
            pass
    finally:
        summary["page_errors"] = errors
        summary["rejected_requests"] = rejected
        (out / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
        server.shutdown()
        server.server_close()
    print(json.dumps(summary), flush=True)
    return 0 if summary["status"] == "passed" else 1


def main():
    args = arguments()
    if args.steps < 1 or args.deadline < 1:
        raise SystemExit("Steps and deadline must be positive")
    if args.worker:
        return run_case(args)
    args.out.mkdir(parents=True, exist_ok=True)
    cases = [case.strip() for case in args.cases.split(",")]
    if any(case not in CASES for case in cases):
        raise SystemExit("Unknown case; choose from: " + ", ".join(CASES))
    results = []
    for case in cases:
        out = args.out / case
        out.mkdir(exist_ok=True)
        cmd = [sys.executable, str(Path(__file__).resolve()), str(args.manifest.resolve()),
               "--dist", str(args.dist.resolve()), "--out", str(out.resolve()), "--worker", case,
               "--steps", str(args.steps), "--browser", args.browser]
        if args.headless:
            cmd.append("--headless")
        if args.profile:
            cmd.append("--profile")
        started = time.monotonic()
        with (out / "worker.log").open("w") as log:
            process = subprocess.Popen(cmd, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
            try:
                process.wait(timeout=args.deadline)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()
                progress = json.loads((out / "progress.json").read_text()) if (out / "progress.json").exists() else {"case": case}
                progress.update(status="timeout", deadline_seconds=args.deadline)
                (out / "summary.json").write_text(json.dumps(progress, indent=2) + "\n")
        summary_file = out / "summary.json"
        summary = json.loads(summary_file.read_text()) if summary_file.exists() else {"case": case, "status": "failed", "error": "worker exited without summary"}
        summary["wall_seconds"] = time.monotonic() - started
        results.append(summary)
        (args.out / "summary.json").write_text(json.dumps(results, indent=2) + "\n")
        print(case, summary["status"], round(summary["wall_seconds"], 2), flush=True)
    return 0 if all(result["status"] == "passed" for result in results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
