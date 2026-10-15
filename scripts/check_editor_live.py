#!/usr/bin/env python3
# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright>=1.64,<2"]
# ///
"""Exercise the Wasm editor's live controls and terminal with a real PTY fixture.

Build with cargo build --workspace and just web-build. No real VMs are modified.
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
OUT = ROOT / "artifacts/editor-live-check"
OUT.mkdir(parents=True, exist_ok=True)
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--browser")
parser.add_argument("--capture-only", action="store_true")
args = parser.parse_args()

with tempfile.TemporaryDirectory(prefix="vmctl-editor-") as directory:
    fixture = Path(directory)
    vm = fixture / "vm"
    shutil.copy(ROOT / "crates/server/tests/fake_vm.py", vm)
    vm.chmod(0o755)
    manifest = fixture / "vm.yaml"
    manifest.write_text("version: '0.6'\nname: lab\nnetworks:\n  lan: {}\nvolumes:\n  data:\n    size: 1GiB\nvms:\n  app:\n    image: fixture/app:latest\n    nics:\n      - network: lan\n    volumes:\n      - source: data\n")
    (fixture / "manifest").write_text(str(manifest))
    (fixture / "state").write_text("running")
    (fixture / "worker-state").write_text("running")
    with manifest.open("a") as out:
        out.write("  worker:\n    image: fixture/app:latest\n    nics:\n      - network: lan\n")
    server = subprocess.Popen([str(ROOT / "target/debug/vmctl-viz-server"), "--listen", "127.0.0.1:0", "--vm-bin", str(vm), "--registry", str(fixture / "registry.json"), "--dist", str(ROOT / "dist")], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        line = server.stdout.readline().strip()
        assert line.startswith("Launcher: "), line
        origin, token = line.removeprefix("Launcher: ").split("/#token=")
        def snapshot():
            with urlopen(Request(origin + "/api/snapshot", headers={"Authorization": "Bearer " + token}), timeout=5) as response:
                return json.load(response)
        def until(predicate):
            deadline = time.monotonic() + 12
            while time.monotonic() < deadline:
                value = snapshot()
                if predicate(value): return value
                time.sleep(.1)
            raise AssertionError(snapshot())
        until(lambda s: len(s["stacks"]) == 1)
        with sync_playwright() as p:
            browser = p.chromium.launch(executable_path=args.browser, args=["--enable-unsafe-swiftshader"])
            page = browser.new_page(viewport={"width":1500,"height":960})
            errors, mutations, output = [], [], bytearray()
            shells, shell_output = {}, {}
            page.on("pageerror", lambda e: errors.append(str(e)))
            def response(r):
                if r.request.method == "POST": mutations.append((r.url, r.status, r.request.post_data))
                if r.request.method == "POST" and r.url.endswith("/terminals") and r.ok:
                    shells[json.loads(r.request.post_data)["name"]] = r.json()["id"]
                if "/api/terminals/" in r.url and "?after=" in r.url and r.ok:
                    output.extend(r.json()["data"])
                    shell_output.setdefault(r.url.split("/terminals/")[1].split("?")[0], bytearray()).extend(r.json()["data"])
            page.on("response", response)
            page.goto(origin + "/?editor#token=" + token)
            page.wait_for_selector("#loading", state="detached")
            page.wait_for_timeout(2000)
            def click(x, y):
                page.mouse.click(x, y)
                page.wait_for_timeout(300)
            # Open the live manifest directly from the editor toolbar.
            click(446, 63)
            page.screenshot(path=str(OUT / "open-live-menu.png"))
            click(411, 91)
            page.wait_for_timeout(1500)
            page.screenshot(path=str(OUT / "editor.png"))
            assert not (fixture / "actions").exists()
            if not args.capture_only:
                click(50, 249)
                page.screenshot(path=str(OUT / "resource-menu.png"))
                click(65, 325)
                page.screenshot(path=str(OUT / "confirm-resource-down.png"))
                click(680, 506)
                until(lambda s: any(r["name"] == "app" and r["state"] == "stopped" for r in s["stacks"][0]["resources"]) and s["stacks"][0]["job"]["state"] == "succeeded")
                assert (fixture / "worker-state").read_text() == "running"
                page.wait_for_timeout(1600)
                page.screenshot(path=str(OUT / "resource-stopped.png"))
                assert json.loads((fixture / "actions").read_text().splitlines()[-1]) == ["stop", "fixture-app-id"]
                # Bring it back with its row menu, then restart just that VM.
                click(50, 249)
                click(65, 300)
                page.screenshot(path=str(OUT / "confirm-resource-up.png"))
                click(710, 506)
                until(lambda s: s["stacks"][0]["state"] == "running" and s["stacks"][0]["job"]["state"] == "succeeded")
                page.wait_for_timeout(1600)
                click(50, 249)
                click(65, 350)
                page.screenshot(path=str(OUT / "confirm-resource-restart.png"))
                click(735, 506)
                until(lambda s: s["stacks"][0]["job"]["action"] == "restart" and s["stacks"][0]["job"]["state"] == "succeeded")
                actions = [json.loads(line) for line in (fixture / "actions").read_text().splitlines()]
                assert actions == [["stop","fixture-app-id"],["start","fixture-app-id"],["stop","fixture-app-id"],["start","fixture-app-id"]], actions
                page.wait_for_timeout(1600)
                # Stack controls remain in the editor and use the saved manifest.
                click(111, 63)
                page.screenshot(path=str(OUT / "confirm-stack-stop.png"))
                click(710, 506)
                until(lambda s: s["stacks"][0]["state"] == "stopped" and s["stacks"][0]["job"].get("resource") is None and s["stacks"][0]["job"]["state"] == "succeeded")
                page.wait_for_timeout(1600)
                click(183, 63)
                page.screenshot(path=str(OUT / "confirm-stack-restart.png"))
                click(755, 520)
                until(lambda s: s["stacks"][0]["state"] == "running" and s["stacks"][0]["job"].get("resource") is None and s["stacks"][0]["job"]["state"] == "succeeded")
                page.wait_for_timeout(1600)
                # Selecting a VM in the tree opens its real PTY automatically.
                click(100, 249)
                def terminal_text(text, vm=None):
                    for _ in range(80):
                        buffer = output if vm is None else shell_output.get(shells.get(vm), b"")
                        if text in buffer: return
                        page.wait_for_timeout(100)
                    raise AssertionError(bytes(buffer))
                terminal_text(b"Fixture shell ready")
                page.screenshot(path=str(OUT / "terminal-connected.png"))
                click(600, 820)
                page.keyboard.type("hello from browser")
                page.keyboard.press("Enter")
                terminal_text(b"fixture:hello from browser")
                page.keyboard.press("Control+c")
                terminal_text(b"^C")
                # Resize the bottom panel and verify the guest PTY dimensions change.
                page.mouse.move(800, 708)
                page.mouse.down()
                page.mouse.move(800, 570, steps=12)
                page.mouse.up()
                page.wait_for_timeout(800)
                click(600, 800)
                page.keyboard.type("size")
                page.keyboard.press("Enter")
                terminal_text(b"fixture:size=")
                page.screenshot(path=str(OUT / "terminal-resized.png"))
                sizes = [json.loads(body)["size"] for url, status, body in mutations if url.endswith("/input") and json.loads(body).get("size")]
                assert len(sizes) >= 2 and sizes[-1]["rows"] > sizes[0]["rows"], sizes
                # Graph selection opens a second VM's shell. Switching through
                # the right-side list must reuse each session and its output.
                app_session = shells["app"]
                # Tree selection frames app in the graph; worker is to its right.
                click(1020, 350)
                terminal_text(b"Fixture shell ready", "worker")
                click(600, 800)
                page.keyboard.type("worker session")
                page.keyboard.press("Enter")
                terminal_text(b"fixture:worker session", "worker")
                page.screenshot(path=str(OUT / "terminal-worker.png"))
                click(973, 667)
                click(600, 800)
                page.keyboard.type("app resumed")
                page.keyboard.press("Enter")
                terminal_text(b"fixture:app resumed", "app")
                assert shells["app"] == app_session
                assert b"fixture:hello from browser" in shell_output[app_session]
                page.screenshot(path=str(OUT / "terminal-app-resumed.png"))
                # Tree selection switches to the worker's existing session too.
                click(100, 273)
                click(600, 800)
                page.keyboard.type("worker resumed")
                page.keyboard.press("Enter")
                terminal_text(b"fixture:worker resumed", "worker")
                # Non-VM selection leaves the current shell alone. Re-selecting
                # the same VM also reopens a hidden terminal panel.
                click(100, 330)
                click(600, 800)
                page.keyboard.type("still worker")
                page.keyboard.press("Enter")
                terminal_text(b"fixture:still worker", "worker")
                click(100, 273)
                click(1059, 585)
                click(100, 273)
                click(600, 800)
                page.keyboard.type("worker reselected")
                page.keyboard.press("Enter")
                terminal_text(b"fixture:worker reselected", "worker")
                assert sum(url.endswith("/terminals") for url, _, _ in mutations) == 2
                assert b"app resumed" not in shell_output[shells["worker"]]
                assert b"worker resumed" not in shell_output[app_session]
                assert all(status == 200 for _, status, _ in mutations), mutations
                # Close both shells from the VM list.
                click(1082, 700)
                click(1082, 667)
                page.wait_for_timeout(500)
                assert sum(url.endswith("/close") for url, _, _ in mutations) == 2
                # A dead backend must leave an observable stale state.
                server.terminate()
                server.wait(timeout=5)
                page.wait_for_timeout(2500)
                page.screenshot(path=str(OUT / "stale.png"))
            assert not errors, errors
            page.remove_listener("response", response)
            browser.close()
        print("Live editor check passed.")
    finally:
        server.terminate()
        server.wait(timeout=5)
