#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright>=1.64.1,<2"]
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

from backend_connection import parse_launcher, auth_headers, browser_url
from editor_actions import open_selected_terminal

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
    manifest.write_text("version: '0.6'\nname: lab\nnetworks:\n  lan: {}\ndevices:\n  chip:\n    image: fixture/chip:latest\nvolumes:\n  data:\n    size: 1GiB\nvms:\n  app:\n    image: fixture/app:latest\n    nics:\n      - network: lan\n    volumes:\n      - source: data\n")
    (fixture / "manifest").write_text(str(manifest))
    (fixture / "state").write_text("running")
    (fixture / "worker-state").write_text("running")
    with manifest.open("a") as out:
        out.write("  worker:\n    image: fixture/app:latest\n    nics:\n      - network: lan\n")
    server = subprocess.Popen([str(ROOT / "target/debug/vmctl-vis-server"), "--listen", "127.0.0.1:0", "--vm-bin", str(vm), "--dist", str(ROOT / "dist")], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        line = server.stdout.readline().strip()
        assert line.startswith("Launcher: "), line
        origin, token = parse_launcher(line.removeprefix("Launcher: "))
        def snapshot():
            with urlopen(Request(origin + "/api/snapshot", headers=auth_headers(token)), timeout=5) as response:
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
            opened_manifests = []
            shells, shell_output = {}, {}
            page.on("pageerror", lambda e: errors.append(str(e)))
            def response(r):
                if r.url.endswith("/manifest") and r.ok: opened_manifests.append(r.json())
                if r.request.method == "POST": mutations.append((r.url, r.status, r.request.post_data))
                if r.request.method == "POST" and r.url.endswith("/terminals") and r.ok:
                    shells[json.loads(r.request.post_data)["name"]] = r.json()["id"]
                if "/api/terminals/" in r.url and "?after=" in r.url and r.ok:
                    output.extend(r.json()["data"])
                    shell_output.setdefault(r.url.split("/terminals/")[1].split("?")[0], bytearray()).extend(r.json()["data"])
            page.on("response", response)
            page.goto(browser_url(origin, token))
            page.wait_for_selector("#loading", state="detached")
            page.wait_for_timeout(2000)
            def click(x, y):
                page.mouse.click(x, y)
                page.wait_for_timeout(300)
            # Open the live manifest directly from the editor toolbar.
            click(80, 20)
            click(140, 78)
            page.screenshot(path=str(OUT / "open-live-menu.png"))
            click(323, 78)
            page.wait_for_timeout(1500)
            page.screenshot(path=str(OUT / "editor.png"))
            assert opened_manifests, "File → Open live stack did not load a manifest"
            assert not (fixture / "actions").exists()
            if not args.capture_only:
                click(50, 233)
                page.screenshot(path=str(OUT / "resource-menu.png"))
                click(65, 309)
                page.screenshot(path=str(OUT / "confirm-resource-down.png"))
                click(680, 506)
                until(lambda s: any(r["name"] == "app" and r["state"] == "stopped" for r in s["stacks"][0]["resources"]) and s["stacks"][0]["job"]["state"] == "succeeded")
                assert (fixture / "worker-state").read_text() == "running"
                page.wait_for_timeout(1600)
                page.screenshot(path=str(OUT / "resource-stopped.png"))
                assert json.loads((fixture / "actions").read_text().splitlines()[-1]) == ["stop", "fixture-app-id"]
                # Bring it back with its row menu, then restart just that VM.
                click(50, 233)
                click(65, 284)
                page.screenshot(path=str(OUT / "confirm-resource-up.png"))
                click(710, 506)
                until(lambda s: s["stacks"][0]["state"] == "running" and s["stacks"][0]["job"]["state"] == "succeeded")
                page.wait_for_timeout(1600)
                click(50, 233)
                click(65, 334)
                page.screenshot(path=str(OUT / "confirm-resource-restart.png"))
                click(735, 506)
                until(lambda s: s["stacks"][0]["job"]["action"] == "restart" and s["stacks"][0]["job"]["state"] == "succeeded")
                actions = [json.loads(line) for line in (fixture / "actions").read_text().splitlines()]
                assert actions == [["stop","fixture-app-id"],["start","fixture-app-id"],["stop","fixture-app-id"],["start","fixture-app-id"]], actions
                page.wait_for_timeout(1600)
                # An unchanged stack uses Up after Stop.
                click(1380, 20)
                click(1320, 100)
                page.screenshot(path=str(OUT / "confirm-stack-stop.png"))
                click(710, 506)
                until(lambda s: s["stacks"][0]["state"] == "stopped" and s["stacks"][0]["job"].get("resource") is None and s["stacks"][0]["job"]["state"] == "succeeded")
                page.wait_for_timeout(1600)
                click(1311, 20)
                page.screenshot(path=str(OUT / "confirm-stack-up.png"))
                click(705, 506)
                until(lambda s: s["stacks"][0]["state"] == "running" and s["stacks"][0]["job"].get("resource") is None and s["stacks"][0]["job"]["action"] == "up" and s["stacks"][0]["job"]["state"] == "succeeded")
                page.wait_for_timeout(1600)
                # Explicit terminal actions open sessions; moving and splitting
                # them is covered more extensively by check_docking.py.
                def terminal_text(text, vm):
                    for _ in range(80):
                        if text in shell_output.get(shells.get(vm), b""): return
                        page.wait_for_timeout(100)
                    raise AssertionError((vm, shell_output))
                for y, name in [(233, "app"), (257, "worker")]:
                    click(100, y)
                    open_selected_terminal(page)
                    terminal_text(b"Fixture shell ready", name)
                    click(600, 820)
                    page.keyboard.type("hello " + name)
                    page.keyboard.press("Enter")
                    terminal_text(("fixture:hello " + name).encode(), name)
                app_session = shells["app"]
                click(100, 233)
                open_selected_terminal(page)
                click(600, 820)
                page.keyboard.press("Control+c")
                terminal_text(b"^C", "app")
                assert shells["app"] == app_session
                assert b"hello worker" not in shell_output[app_session]
                assert sum(url.endswith("/terminals") for url, _, _ in mutations) == 2
                page.screenshot(path=str(OUT / "terminal-connected.png"))
                # Close uses the session controls, independently of hiding tabs.
                click(1031, 739)
                click(100, 257)
                open_selected_terminal(page)
                click(1031, 739)
                page.wait_for_timeout(500)
                assert sum(url.endswith("/close") for url, _, _ in mutations) == 2
                assert all(status == 200 for _, status, _ in mutations), mutations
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
