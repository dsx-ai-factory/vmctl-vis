#!/usr/bin/env python3
# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright>=1.64,<2"]
# ///
"""Exercise the actual Wasm launcher against a controlled vmctl subprocess.

Build first with cargo build --workspace and just web-build.
No real VM operations are performed. Screenshots go to artifacts/launcher-check.
"""
import argparse
import json
import os
import shutil
import subprocess
import tempfile
import time
from pathlib import Path
from urllib.request import Request, urlopen

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "artifacts/launcher-check"
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--capture-only", action="store_true")
parser.add_argument("--browser", help="Path to an installed Chromium executable")
parser.add_argument("--native", action="store_true", help="Also smoke-test the native window (needs a display)")
args = parser.parse_args()
OUT.mkdir(parents=True, exist_ok=True)

with tempfile.TemporaryDirectory(prefix="vmctl-launcher-") as directory:
    fixture = Path(directory)
    vm = fixture / "vm"
    shutil.copy(ROOT / "crates/server/tests/fake_vm.py", vm)
    vm.chmod(0o755)
    manifest = fixture / "vm.yaml"
    manifest.write_text("""version: '0.6'
name: lab
networks:
  lan: {}
devices:
  chip:
    image: fixture/chip:latest
volumes:
  data:
    size: 1GiB
vms:
  app:
    image: fixture/app:latest
    nics:
      - network: lan
""")
    (fixture / "manifest").write_text(str(manifest))
    (fixture / "state").write_text("running")
    server = subprocess.Popen(
        [str(ROOT / "target/debug/vmctl-viz-server"), "--listen", "127.0.0.1:0",
         "--vm-bin", str(vm), "--registry", str(fixture / "library.json"), "--dist", str(ROOT / "dist")],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    )
    try:
        line = server.stdout.readline().strip()
        assert line.startswith("Launcher: "), line
        launch_url = line.removeprefix("Launcher: ")
        origin, token = launch_url.split("/#token=")

        def snapshot():
            request = Request(origin + "/api/snapshot", headers={"Authorization": "Bearer " + token})
            with urlopen(request, timeout=5) as response:
                return json.load(response)

        def until(predicate, seconds=10):
            deadline = time.monotonic() + seconds
            while time.monotonic() < deadline:
                result = snapshot()
                if predicate(result):
                    return result
                time.sleep(0.1)
            raise AssertionError(snapshot())

        until(lambda s: s["stacks"] and s["stacks"][0]["state"] == "running")
        with sync_playwright() as p:
            browser = p.chromium.launch(executable_path=args.browser, args=["--enable-unsafe-swiftshader"])
            page = browser.new_page(viewport={"width": 1500, "height": 960})
            errors, snapshots = [], []
            page.on("pageerror", lambda e: errors.append(str(e)))
            def remember(response):
                if response.url.endswith("/api/snapshot") and response.ok:
                    snapshots.append(response)
            page.on("response", remember)
            def latest():
                return snapshots[-1].json()
            page.goto(launch_url)
            page.wait_for_selector("#loading", state="detached")
            page.wait_for_timeout(1800)
            assert "#token=" not in page.url
            assert snapshots and latest()["stacks"][0]["state"] == "running"
            assert not (fixture / "actions").exists(), "live connection mutated resources"
            page.screenshot(path=str(OUT / "connected.png"))
            if not args.capture_only:
                # Observe a state change made outside the launcher.
                (fixture / "state").write_text("stopped")
                page.wait_for_timeout(3500)
                assert latest()["stacks"][0]["state"] == "stopped"
                page.screenshot(path=str(OUT / "external-stop.png"))

                def click(x, y):
                    page.mouse.click(x, y)
                    page.wait_for_timeout(300)

                # Register the original manifest: the existing entry must be reused.
                click(120, 322)
                page.keyboard.insert_text(str(manifest))
                page.wait_for_timeout(300)
                page.screenshot(path=str(OUT / "register-input.png"))
                click(75, 350)
                page.wait_for_timeout(2500)
                page.screenshot(path=str(OUT / "registered.png"))
                assert len(latest()["stacks"]) == 1
                assert (fixture / "library.json").exists()
                assert not (fixture / "actions").exists()

                # Up / confirmation, then wait for the actual subprocess job.
                click(327, 215)
                page.screenshot(path=str(OUT / "confirm-up.png"))
                click(580, 506)
                until(lambda s: s["stacks"][0].get("job") and s["stacks"][0]["job"]["state"] == "succeeded")
                page.wait_for_timeout(2000)
                assert latest()["stacks"][0]["state"] == "running"
                page.screenshot(path=str(OUT / "activity.png"))
                actions = [json.loads(line) for line in (fixture / "actions").read_text().splitlines()]
                assert len(actions) == 1 and actions[0][:2] == ["stack", "up"]
                # Topology and editor fetch the original host manifest over HTTP.
                with page.expect_response(lambda r: r.url.endswith("/manifest") and r.ok):
                    click(470, 297)
                page.wait_for_timeout(500)
                page.screenshot(path=str(OUT / "topology.png"))
                with page.expect_response(lambda r: r.url.endswith("/manifest") and r.ok):
                    click(720, 216)
                page.wait_for_timeout(500)
                page.screenshot(path=str(OUT / "editor.png"))
                click(94, 23)

            if args.native:
                subprocess.run(
                    [str(ROOT / "target/debug/vmctl-viz"), "--backend", origin,
                     "--backend-token", token, "--quit-after", "3"],
                    check=True, timeout=30, capture_output=True, text=True,
                )
                subprocess.run(
                    [str(ROOT / "target/debug/vmctl-viz"), "--vm-bin", str(vm), "--quit-after", "3"],
                    env={**os.environ, "XDG_STATE_HOME": str(fixture / "native-state")},
                    check=True, timeout=30, capture_output=True, text=True,
                )
            assert not errors, errors
            if not args.capture_only:
                server.terminate()
                server.wait(timeout=5)
                page.wait_for_timeout(2500)
                page.screenshot(path=str(OUT / "disconnected.png"))
                click(327, 215)
                assert len((fixture / "actions").read_text().splitlines()) == 1
            page.remove_listener("response", remember)
            browser.close()
        print("Launcher smoke passed: discovered CLI deployment, authenticated browser connection"
              + (", native window" if args.native else "") + ".")
    finally:
        server.terminate()
        try:
            server.wait(timeout=5)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait(timeout=5)
