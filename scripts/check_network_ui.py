#!/usr/bin/env python3
# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright>=1.64,<2"]
# ///
"""Browser capture/log smoke test using a streaming pcap fixture; no VM changes.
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

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "artifacts/network-check"
OUT.mkdir(parents=True, exist_ok=True)
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--browser")
parser.add_argument("--capture-only", action="store_true")
parser.add_argument("--related", action="store_true", help="Give each VNI a unique connection and verify related plain traffic")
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
    server = subprocess.Popen([str(ROOT / "target/debug/vmctl-viz-server"), "--listen", "127.0.0.1:0", "--vm-bin", str(fixture / "vm"), "--capture-bin", str(fixture / "capture"), "--dist", str(ROOT / "dist")], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        line = server.stdout.readline().strip()
        assert line.startswith("Launcher: "), line
        origin, token = line.removeprefix("Launcher: ").split("/#token=")
        def api(route):
            with urlopen(Request(origin + "/api" + route, headers={"Authorization": "Bearer " + token}), timeout=5) as r: return json.load(r)
        deadline = time.monotonic() + 10
        while not api("/snapshot")["stacks"]:
            assert time.monotonic() < deadline
            time.sleep(.1)
        with sync_playwright() as p:
            browser = p.chromium.launch(executable_path=args.browser, args=["--enable-unsafe-swiftshader"])
            context = browser.new_context(viewport={"width":1500,"height":960}, permissions=["clipboard-read", "clipboard-write"])
            page = context.new_page()
            errors, starts, snapshots, closes = [], [], [], []
            page.on("pageerror", lambda e: errors.append(str(e)))
            def response(r):
                if "/api/" not in r.url or not r.ok: return
                if r.request.method == "POST" and r.url.endswith("/network"): starts.append(r.json()["id"])
                if r.request.method == "GET" and "/api/network/" in r.url: snapshots.append(r.json())
                if r.request.method == "POST" and "/api/network/" in r.url and r.url.endswith("/close"): closes.append(r.url)
            page.on("response", response)
            page.goto(origin + "/?editor#token=" + token)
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
                click(450,754)  # Pause the table while capture continues.
                click(400,785)
                page.keyboard.type("app 5001 10.0.0.2")
                page.wait_for_timeout(400)
                click(700,818)
                filtered = json.loads(page.evaluate("navigator.clipboard.readText()"))
                assert filtered and all(f["vni"] == 5001 and f["network"] == "fabric" for f in filtered), filtered
                page.screenshot(path=str(OUT / "network-search.png"))
                page.wait_for_timeout(600)
                click(700,818)
                assert json.loads(page.evaluate("navigator.clipboard.readText()")) == filtered
                click(400,785)
                page.keyboard.press("Control+a")
                page.keyboard.press("Backspace")
                page.wait_for_timeout(250)
                click(820,788)
                page.keyboard.type("5002")
                page.wait_for_timeout(300)
                page.screenshot(path=str(OUT / "network-vni-filter.png"))
                click(700,818)
                filtered = json.loads(page.evaluate("navigator.clipboard.readText()"))
                assert filtered and all(f["vni"] == 5002 for f in filtered), filtered
                click(945,788)  # Include related traffic.
                click(758,740)  # Color both tagged and related pulses by VNI.
                page.screenshot(path=str(OUT / "network-related.png"))
                click(900,818)
                related_rows = json.loads(page.evaluate("navigator.clipboard.readText()"))
                if args.related:
                    plain = [f for f in related_rows if f["vni"] is None]
                    assert plain and all(f["related_vni"]["vni"] == 5002 and f["network"] == "lan" for f in plain), related_rows
                    tagged_ids = {f["id"] for f in related_rows if f["vni"] == 5002}
                    assert all(f["related_vni"]["evidence_flow_id"] in tagged_ids for f in plain)
                else:
                    assert related_rows == filtered, "overlapping tenant tuples must remain unassigned"
                click(945,788)  # Turn it off; strict results must be unchanged.
                click(700,818)
                assert json.loads(page.evaluate("navigator.clipboard.readText()")) == filtered
                click(1030,788)  # Reset filters.
                click(700,818)
                all_rows = json.loads(page.evaluate("navigator.clipboard.readText()"))
                assert {f["vni"] for f in all_rows} == {None,5001,5002}
                count = sum(l["packets"] for l in snapshots[-1]["links"])
                click(420,718)  # Terminal tab must not stop capture or narrow it.
                page.wait_for_timeout(800)
                assert sum(l["packets"] for l in snapshots[-1]["links"]) > count
                assert len(starts) == 1 and not closes
                click(510,718)  # Return to the Network tab.
                click(450,754)  # Resume table.
                page.mouse.move(800,685)
                page.mouse.down()
                page.mouse.move(800,530,steps=12)
                page.mouse.up()
                page.wait_for_timeout(500)
                click(965,590)  # Show coverage after making room for the table.
                page.screenshot(path=str(OUT / "network-coverage.png"))
                click(345,589)  # Stop capture in the resized panel.
                page.wait_for_timeout(500)
                assert len(closes) == 1, closes
                assert all(not Path(f"/proc/{(fixture / (name + '.pid')).read_text()}").exists() for name in ("br-lan","br-fabric"))
                page.screenshot(path=str(OUT / "network-stopped.png"))

            assert not errors, errors
            page.remove_listener("response", response)
            browser.close()
        assert not (fixture / "actions").exists()
        print("Network UI check passed.")
    finally:
        server.terminate()
        server.wait(timeout=5)
