#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright>=1.64.1,<2"]
# ///
"""Profile a live stack's traffic visualization at a fixed 1500x960 viewport.

Start an optimized backend/UI, then `just traffic STACK --duration 300`.
Pass the backend's stdout log (containing its Launcher URL) and stack name.
Captures all-network animation, search, and animation with the log hidden.
The stack must already be running; this script only opens/closes a capture.
Rust scopes require a --features profile frontend and --profile here. Measure
uninstrumented timings separately. Artifacts contain local packet metadata.
"""
import argparse
import bisect
from collections import Counter, defaultdict
from contextlib import nullcontext
import gzip
import json
from pathlib import Path
import time
from urllib.request import Request, urlopen

from playwright.sync_api import sync_playwright

from backend_connection import parse_launcher, auth_headers

# Keep the same callback/draw instrumentation as the navigation benchmark.
INSTRUMENTATION = Path(__file__).with_name("profile_frames.js").read_text()


def stats(values):
    values = sorted(values)
    return dict(count=len(values), median_ms=values[len(values)//2] if values else 0,
                p95_ms=values[min(len(values)-1, int(len(values)*.95))] if values else 0,
                p99_ms=values[min(len(values)-1, int(len(values)*.99))] if values else 0,
                p999_ms=values[min(len(values)-1, int(len(values)*.999))] if values else 0,
                max_ms=max(values, default=0), over_16ms=sum(v > 16.7 for v in values))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--backend-log", type=Path, required=True)
    parser.add_argument("--stack", required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--browser", default="/usr/bin/google-chrome")
    parser.add_argument("--headed", action="store_true")
    parser.add_argument("--angle", choices=["gl", "vulkan", "swiftshader"],
                        help="Select Chromium's graphics backend; Vulkan also enables its Vulkan compositor")
    parser.add_argument("--profile", action="store_true")
    parser.add_argument("--seconds", type=int, default=48)
    parser.add_argument("--warmup", type=int, default=12)
    recording = parser.add_mutually_exclusive_group()
    recording.add_argument("--replay", type=Path, help="Replay recorded NetworkSnapshot JSON lines (.gz) instead of starting a live capture")
    recording.add_argument("--record", type=Path, help="Save live snapshot responses as gzipped JSON lines for repeatable comparisons")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    if args.record:
        args.record.parent.mkdir(parents=True, exist_ok=True)
    url = next(line.removeprefix("Launcher: ") for line in args.backend_log.read_text().splitlines()
               if line.startswith("Launcher: "))
    origin, token = parse_launcher(url)

    def api(route, body=None):
        request = Request(origin + "/api" + route,
                          headers={**auth_headers(token), "Content-Type": "application/json"},
                          data=json.dumps(body).encode() if body is not None else None)
        with urlopen(request, timeout=20) as response:
            return json.load(response)

    snapshot = api("/snapshot")
    index = next(i for i, stack in enumerate(snapshot["stacks"]) if stack["name"] == args.stack)
    errors, navigations, polls, captures, scopes, intervals = [], [], [], [], [], []
    latest = None
    dropped = 0
    with (gzip.open(args.record, "wb", compresslevel=1) if args.record else nullcontext()) as recorded, sync_playwright() as p:
        browser = p.chromium.launch(executable_path=args.browser, headless=not args.headed,
                                   args=["--enable-unsafe-swiftshader"]
                                   + (["--use-angle=" + args.angle] if args.angle else [])
                                   + (["--enable-features=Vulkan,VulkanFromANGLE"] if args.angle == "vulkan" else []))
        page = browser.new_page(viewport={"width": 1500, "height": 960})
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.on("framenavigated", lambda frame: navigations.append(frame.url) if frame == page.main_frame else None)
        page.add_init_script(INSTRUMENTATION)
        if args.replay:
            with gzip.open(args.replay, "rb") as replay_file:
                replay = replay_file.read().splitlines()
            replay_start = None
            replay_times = [json.loads(row)["observed_at_ms"] for row in replay]
            assert replay_times[-1] - replay_times[0] >= (args.warmup + args.seconds * 3 + 5) * 1000, "Recording is too short"

            def replay_route(route):
                nonlocal replay_start
                if route.request.method == "POST":
                    route.fulfill(json={"id": "profile-replay"})
                    return
                if replay_start is None:
                    replay_start = time.monotonic()
                elapsed = (time.monotonic() - replay_start) * 1000
                index = max(0, bisect.bisect_right(replay_times, replay_times[0] + elapsed) - 1)
                route.fulfill(body=replay[index], content_type="application/json")

            page.route("**/api/stacks/*/network", replay_route)
            page.route("**/api/network/profile-replay", replay_route)

        def response(r):
            nonlocal latest
            if "/api/" not in r.url or not r.ok:
                return
            if r.request.method == "POST" and r.url.endswith("/network"):
                captures.append(r.json()["id"])
            elif r.request.method == "GET" and "/api/network/" in r.url:
                body = r.body()
                latest = json.loads(body)
                if recorded:
                    recorded.write(body + b"\n")
                polls.append(dict(time=latest["observed_at_ms"], flows=len(latest["flows"]),
                                  bytes=len(body), packets=sum(l["packets"] for l in latest["links"]),
                                  capturing=sum(l["state"] == "capturing" for l in latest["links"]),
                                  evicted=latest["evicted_flows"],
                                  vnis=sorted({f["vni"] for f in latest["flows"] if f["vni"] is not None})))
        page.on("response", response)

        def click(x, y):
            page.mouse.click(x, y)
            page.wait_for_timeout(350)

        def drain():
            nonlocal dropped
            if args.profile:
                capture = page.evaluate("""() => {
                    const c = vmctlProfile.take();
                    c.scopes = c.scopes.filter(s => s.name.includes('vmctl_') ||
                        s.name.includes('Context::run_dyn') ||
                        s.name.includes('Context::tessellate') ||
                        s.name.includes('Painter::paint_primitives'));
                    return c;
                }""")
                scopes.extend(capture["scopes"])
                dropped += capture["dropped"]

        def measure(name, seconds):
            start = page.evaluate("n => {graphPerf.phase=n; return performance.now()}", name)
            # Drain frequently; a long live run otherwise exceeds the bounded collector.
            for _ in range(seconds):
                page.wait_for_timeout(1000)
                drain()
            end = page.evaluate("() => {graphPerf.phase=''; return performance.now()}")
            intervals.append((name, start, end))
            page.screenshot(path=str(args.out / (name + ".png")))
            print(f"Captured {name}: {seconds}s, {polls[-1] if polls else 'no polls'}", flush=True)

        try:
            page.goto(origin + "/?editor" + ("&profile" if args.profile else "") + "#" + parts.fragment)
            page.bring_to_front()
            page.wait_for_selector("#loading", state="detached")
            page.wait_for_timeout(1800)
            click(80, 20)
            page.mouse.move(140, 78)
            page.wait_for_timeout(500)
            click(345, 78 + index * 27)
            page.wait_for_timeout(1800)
            # Verify we opened the requested manifest through the real menu.
            click(80, 20)
            with page.expect_download() as download:
                click(140, 143)
            download.value.save_as(args.out / "topology.json")
            topology = json.loads((args.out / "topology.json").read_text())
            assert topology["name"] == args.stack, topology["name"]
            click(510, 704)
            page.screenshot(path=str(args.out / "before-capture.png"))
            click(355, 738)
            for _ in range(args.warmup):
                page.wait_for_timeout(1000)
                if args.profile:
                    page.evaluate("() => { vmctlProfile.take(); }")
            assert len(captures) == 1 and latest and latest["flows"], "Capture did not start or no live traffic"
            assert all(l["state"] == "capturing" for l in latest["links"]), latest["links"]
            # Token removal is a same-document navigation during startup.
            navigations.clear()
            click(327, 90)  # Fix the camera before every comparison.
            cdp = page.context.new_cdp_session(page)
            cdp.send("Profiler.enable")
            cdp.send("Profiler.setSamplingInterval", {"interval": 1000})
            cdp.send("Profiler.start")
            page.mouse.move(1090, 690)
            measure("traffic-log", args.seconds)
            click(400, 770)
            page.keyboard.type("UDP")
            page.mouse.move(1090, 690)
            measure("traffic-search", args.seconds)
            click(400, 770)
            page.keyboard.press("Control+a")
            page.keyboard.press("Backspace")
            click(420, 704)  # Terminal tab: animation continues, flow table is hidden.
            page.mouse.move(1090, 690)
            page.bring_to_front()
            for i in range(18):
                page.mouse.move(660 + i % 2, 400)
                page.mouse.wheel(0, -50)
                page.wait_for_timeout(20)
            page.wait_for_timeout(500)
            page.mouse.move(1090, 690)
            measure("traffic-graph-zoom", args.seconds)
            cpu = cdp.send("Profiler.stop")["profile"]
            (args.out / "cpu.cpuprofile").write_text(json.dumps(cpu))
            (args.out / "network-snapshot.json").write_text(json.dumps(latest))
            raw = page.evaluate("({frames:graphPerf.frames,cadence:graphPerf.cadence})")
            environment = page.evaluate("({renderer:graphPerf.renderer,userAgent:navigator.userAgent,dpr:devicePixelRatio,width:innerWidth,height:innerHeight,contextLost:graphPerf.gl?.isContextLost() ?? null,contextLosses:graphPerf.contextLosses})")
            assert not environment["contextLost"] and not environment["contextLosses"], "Graphics context was lost; reject timing results"
            summary = dict(environment=environment, headed=args.headed, angle=args.angle,
                           rust_instrumentation=args.profile,
                           replay=str(args.replay) if args.replay else None,
                           errors=errors, nodes=len(topology["nodes"]), edges=len(topology["edges"]),
                           capture_networks=len(latest["links"]), polls=polls, phases={})
            for name, start, end in intervals:
                frames = [f for f in raw["frames"] if f["phase"] == name and f["rendered"]]
                assert frames, name
                result = stats([f["ms"] for f in frames])
                result["cadence"] = stats([f["ms"] for f in raw["cadence"] if f["phase"] == name])
                result["draw_calls_per_frame"] = sum(f["drawCalls"] for f in frames)/len(frames)
                if args.profile:
                    grouped = defaultdict(list)
                    for scope in scopes:
                        if start <= scope["startTime"] < end:
                            grouped[scope["name"]].append(scope["duration"])
                    result["scopes"] = sorted([dict(name=k, calls=len(v), total_ms=sum(v),
                                                     per_frame_ms=sum(v)/len(frames), **stats(v))
                                                for k, v in grouped.items()], key=lambda s: -s["total_ms"])
                summary["phases"][name] = result
            nodes = {n["id"]: n for n in cpu["nodes"]}
            summary["hot_functions"] = [dict(function=nodes[n]["callFrame"]["functionName"], samples=count)
                                        for n, count in Counter(cpu.get("samples", [])).most_common(35)]
            (args.out / "frames.json").write_text(json.dumps(raw))
            (args.out / "summary.json").write_text(json.dumps(summary, indent=2))
            if args.profile:
                (args.out / "rust-scopes.json").write_text(json.dumps(scopes))
                (args.out / "rust-trace.json").write_text(json.dumps({"traceEvents": [
                    dict(name=s["name"], ph="X", pid=1, tid=1, ts=s["startTime"]*1000, dur=s["duration"]*1000)
                    for s in scopes]}))
                assert scopes and not dropped, f"Missing/overflowed Rust scopes: {dropped}"
            assert not navigations and not errors, (navigations, errors)
            assert polls[-1]["packets"] > polls[0]["packets"], "No traffic during capture"
            print(json.dumps({k:{a:b for a,b in v.items() if a != "scopes"} for k,v in summary["phases"].items()}, indent=2))
        finally:
            page.remove_listener("response", response)
            try:
                if not args.replay:
                    for capture in captures:
                        api(f"/network/{capture}/close", {})
            finally:
                browser.close()


if __name__ == "__main__":
    main()
