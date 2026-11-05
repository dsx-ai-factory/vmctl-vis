#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright>=1.64.1,<2"]
# ///
"""Browser capture/summary smoke test using a streaming pcap fixture; no VM changes.
Build cargo build --workspace and just web-build first.
"""
import argparse
import json
import shutil
import subprocess
import tempfile
import time
from pathlib import Path
from urllib.request import Request, urlopen
from playwright.sync_api import sync_playwright

from backend_connection import parse_launcher, auth_headers, browser_url

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "artifacts/network-check"
OUT.mkdir(parents=True, exist_ok=True)
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--browser")
parser.add_argument("--capture-only", action="store_true")
parser.add_argument("--related", action="store_true", help="Use distinct connections for each VNI")
args = parser.parse_args()
with tempfile.TemporaryDirectory(prefix="vmctl-network-ui-") as directory:
    fixture = Path(directory)
    if args.related:
        (fixture / "related-traffic").touch()
    for source, name in [("fake_vm.py", "vm"), ("fake_tcpdump.py", "capture")]:
        shutil.copy(ROOT / "crates/server/tests" / source, fixture / name)
        (fixture / name).chmod(0o755)
    manifest = fixture / "vm.yaml"
    manifest.write_text("version: '0.6'\nname: lab\nnetworks:\n  lan: {}\n  fabric: {}\nvms:\n  app:\n    image: fixture\n    nics:\n      - network: lan\n      - network: fabric\n  worker:\n    image: fixture\n    nics:\n      - network: lan\n      - network: fabric\n")
    (fixture / "manifest").write_text(str(manifest))
    for name in ("state", "worker-state"): (fixture / name).write_text("running")
    def machine(number):
        return {"nics": [{"network_name": name, "network_id": name, "mac": f"02:00:00:00:00:0{number}"} for name in ("lan", "fabric")], "runtime": {"nics": [{"network_id": name, "namespace_pid": "backend"} for name in ("lan", "fabric")]}}
    (fixture / "capture-metadata.json").write_text(json.dumps({"app": machine(1), "worker": machine(2)}))
    server = subprocess.Popen([str(ROOT / "target/debug/vmctl-vis-server"), "--listen", "127.0.0.1:0", "--vm-bin", str(fixture / "vm"), "--capture-bin", str(fixture / "capture"), "--dist", str(ROOT / "dist")], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        line = server.stdout.readline().strip()
        assert line.startswith("Launcher: "), line
        origin, token = parse_launcher(line.removeprefix("Launcher: "))
        def api(route):
            with urlopen(Request(origin + "/api" + route, headers=auth_headers(token)), timeout=5) as r: return json.load(r)
        deadline = time.monotonic() + 10
        while not api("/snapshot")["stacks"]:
            assert time.monotonic() < deadline
            time.sleep(.1)
        with sync_playwright() as p:
            browser = p.chromium.launch(executable_path=args.browser, args=["--enable-unsafe-swiftshader"])
            context = browser.new_context(viewport={"width":1500,"height":960})
            page = context.new_page()
            errors, starts, snapshots, closes = [], [], [], []
            page.on("pageerror", lambda e: errors.append(str(e)))
            def response(r):
                if "/api/" not in r.url or not r.ok: return
                if r.request.method == "POST" and r.url.endswith("/network"): starts.append(r.json()["id"])
                if r.request.method == "GET" and "/api/network/" in r.url: snapshots.append(r.json())
                if r.request.method == "POST" and "/api/network/" in r.url and r.url.endswith("/close"): closes.append(r.url)
            def finished(request):
                response(request.response())
            page.on("requestfinished", finished)
            page.goto(browser_url(origin, token, editor=True))
            page.wait_for_selector("#loading", state="detached")
            page.wait_for_timeout(2000)
            def click(x,y):
                page.mouse.click(x,y)
                page.wait_for_timeout(350)
            for point in [(80,20), (140,78), (323,78)]:  # File → Open live stack → lab
                click(*point)
            page.wait_for_timeout(1400)
            page.screenshot(path=str(OUT / "editor.png"))
            # Bottom panel's Network tab, next to Activity and Terminal.
            click(510,718)
            page.screenshot(path=str(OUT / "network-empty.png"))
            click(350,750)
            page.wait_for_timeout(2000)
            page.screenshot(path=str(OUT / "network-live.png"))
            if not args.capture_only:
                assert len(starts) == 1, starts
                assert snapshots and len(snapshots[-1]["links"]) == 2, snapshots
                assert all(l["state"] == "capturing" for l in snapshots[-1]["links"])
                assert {f["vni"] for f in snapshots[-1]["flows"]} == {None,5001,5002}
                # Summary links still select topology traffic filters.
                click(340,839)
                click(710,839)
                page.screenshot(path=str(OUT / "network-vni-filter.png"))
                click(1065,771)  # Reset filters.
                count = sum(l["packets"] for l in snapshots[-1]["links"])
                click(420,718)  # Capture continues while another tab is visible.
                page.wait_for_timeout(800)
                assert sum(l["packets"] for l in snapshots[-1]["links"]) > count
                assert len(starts) == 1 and not closes
                click(510,718)
                page.mouse.move(800,685)
                page.mouse.down()
                page.mouse.move(800,530,steps=12)
                page.mouse.up()
                page.wait_for_timeout(500)
                page.screenshot(path=str(OUT / "network-expanded.png"))
                page.screenshot(path=str(OUT / "network-panel.png"), clip={"x":303,"y":534,"width":800,"height":402})
                for width in (1100, 900):
                    page.set_viewport_size({"width": width, "height": 960})
                    page.wait_for_timeout(500)
                    page.screenshot(path=str(OUT / f"network-width-{width}.png"))
                click(625,616)
                page.screenshot(path=str(OUT / "network-compact-filters.png"))
                page.keyboard.press("Escape")
                click(625,584)
                page.screenshot(path=str(OUT / "network-compact-display.png"))
                page.keyboard.press("Escape")
                page.set_viewport_size({"width": 1500, "height": 960})
                page.wait_for_timeout(500)
                page.mouse.dblclick(510,550,delay=100)
                page.wait_for_timeout(500)
                page.screenshot(path=str(OUT / "network-maximized.png"))
                click(167,20)
                click(200,289)
                page.screenshot(path=str(OUT / "network-light.png"))
                click(110,60)
                page.screenshot(path=str(OUT / "network-light-docked.png"))

                # Add summary rows to the browser response only. Real capture
                # still owns exactly the two fixture interfaces.
                def many_networks(route):
                    if route.request.method != "GET":
                        route.continue_()
                        return
                    response = route.fetch()
                    data = response.json()
                    template = data["links"][0]
                    data["links"].extend(
                        dict(template, network=f"network-{i:02}", interface=f"br-{i:02}", vnis=[])
                        for i in range(60)
                    )
                    route.fulfill(response=response, json=data)
                page.route("**/api/network/*", many_networks)
                page.wait_for_timeout(1200)
                assert len(snapshots[-1]["links"]) == 62
                click(345,584)
                page.wait_for_timeout(500)
                assert len(closes) == 1, closes
                assert all(not Path(f"/proc/{(fixture / (name + '.pid')).read_text()}").exists() for name in ("br-lan","br-fabric"))
                page.mouse.move(800,800)
                before = page.screenshot(path=str(OUT / "network-many-top.png"), clip={"x":303,"y":534,"width":800,"height":402})
                page.mouse.wheel(0,3000)
                page.wait_for_timeout(700)
                after = page.screenshot(path=str(OUT / "network-many-bottom.png"), clip={"x":303,"y":534,"width":800,"height":402})
                assert before != after, "Network summary did not scroll"
                page.screenshot(path=str(OUT / "network-stopped.png"))

            assert not errors, errors
            page.remove_listener("requestfinished", finished)
            browser.close()
        assert not (fixture / "actions").exists()
        print("Network UI check passed.")
    finally:
        server.terminate()
        server.wait(timeout=5)
