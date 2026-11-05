#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright>=1.64.1,<2"]
# ///
"""Check Up → edit → apply/restart → observation using the real backend and fake VMs.

Build with cargo build -p vmctl-vis-server and just web-build. Canvas coordinates
use a fixed 1500×960 viewport. No real infrastructure is changed.
"""
import argparse
import json
import shutil
import subprocess
import tempfile
from pathlib import Path
from urllib.request import Request, urlopen

from playwright.sync_api import sync_playwright

from backend_connection import parse_launcher, auth_headers

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "artifacts/state-drift-check"
OUT.mkdir(parents=True, exist_ok=True)
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--browser")
args = parser.parse_args()

with tempfile.TemporaryDirectory(prefix="vmctl-drift-") as directory:
    fixture = Path(directory)
    vm = fixture / "vm"
    shutil.copy(ROOT / "crates/server/tests/fake_vm.py", vm)
    vm.chmod(0o755)
    manifest = fixture / "vm.yaml"
    original = "version: '0.6'\nname: lab\nnetworks:\n  lan:\n    mtu: 1500\ndevices:\n  chip:\n    image: fixture/chip:latest\nvolumes:\n  data:\n    size: 1GiB\nvms:\n  app:\n    image: fixture/app:latest\n    cpus: 2\n    memory_mib: 2048\n    nics:\n      - network: lan\n"
    manifest.write_text(original)
    (fixture / "manifest").write_text(str(manifest))
    (fixture / "state").write_text("stopped")
    server = subprocess.Popen([
        str(ROOT / "target/debug/vmctl-vis-server"), "--listen", "127.0.0.1:0",
        "--vm-bin", str(vm), "--dist", str(ROOT / "dist"),
    ], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        url = server.stdout.readline().strip().removeprefix("Launcher: ")
        origin, token = parse_launcher(url)

        def snapshot():
            with urlopen(Request(origin + "/api/snapshot", headers=auth_headers(token)), timeout=5) as response:
                return json.load(response)

        with sync_playwright() as p:
            browser = p.chromium.launch(executable_path=args.browser, args=["--enable-unsafe-swiftshader"])
            page = browser.new_page(viewport={"width": 1500, "height": 960})
            errors, applies, stack_actions = [], [], []
            page.on("pageerror", lambda e: errors.append(str(e)))
            page.on("request", lambda r: applies.append(json.loads(r.post_data)) if r.url.endswith("/apply") and r.method == "POST" else None)
            page.on("request", lambda r: stack_actions.append(json.loads(r.post_data)) if r.url.endswith("/actions") and r.method == "POST" else None)
            page.goto(url)
            page.wait_for_selector("#loading", state="detached")
            page.wait_for_timeout(2500)

            def click(x, y):
                page.mouse.click(x, y)
                page.wait_for_timeout(350)

            for point in [(80, 20), (140, 78), (323, 78)]:
                click(*point)
            page.wait_for_timeout(1500)
            before = snapshot()["stacks"][0]["revision"]
            page.screenshot(path=str(OUT / "before.png"))
            # An unchanged model uses Up, preserving the host file and avoiding Stop.
            page.mouse.move(1311, 20)
            page.wait_for_timeout(1000)
            page.screenshot(path=str(OUT / "unchanged-tooltip.png"))
            click(1311, 20)
            page.screenshot(path=str(OUT / "up-review.png"))
            click(705, 506)
            for _ in range(100):
                state = snapshot()["stacks"][0]
                if (state.get("job") or {}).get("state") == "succeeded":
                    break
                page.wait_for_timeout(100)
            else:
                raise AssertionError(state)
            assert state["job"]["action"] == "up" and state["state"] == "running", state
            assert not applies and stack_actions == [{"action": "up"}], (applies, stack_actions)
            assert manifest.read_text() == original and state["revision"] == before
            up = ["stack", "up", "-f", str(manifest), "--force"]
            assert [json.loads(line) for line in (fixture / "actions").read_text().splitlines()] == [up]
            page.wait_for_timeout(1500)
            (fixture / "apply-metadata.json").write_text(json.dumps({"app": {"cpus": 8}}))
            click(100, 233)  # app → existing Properties panel
            click(1268, 252)  # CPU field
            page.keyboard.press("Control+a")
            page.keyboard.type("8")
            click(1200, 94)  # reveal model/runtime values
            assert manifest.read_text() == original, "Editing wrote to the host"
            page.screenshot(path=str(OUT / "drift-values.png"))
            page.mouse.move(1311, 20)
            page.wait_for_timeout(1000)
            page.screenshot(path=str(OUT / "changed-tooltip.png"))
            click(1311, 20)
            page.screenshot(path=str(OUT / "apply-review.png"))
            click(576, 545)
            for _ in range(100):
                state = snapshot()["stacks"][0]
                if (state.get("job") or {}).get("state") == "succeeded" and state["revision"] != before:
                    break
                page.wait_for_timeout(100)
            else:
                raise AssertionError(state)
            assert len(applies) == 1 and applies[0]["expected_revision"] == before, applies
            assert "cpus: 8" in applies[0]["yaml"]
            assert manifest.read_text() == applies[0]["yaml"]
            app = next(r for r in state["resources"] if r["kind"] == "VM" and r["name"] == "app")
            assert app["observed"]["CPUs"] == "8", app
            actions = [json.loads(line) for line in (fixture / "actions").read_text().splitlines()]
            assert actions == [up, ["stack", "stop", "-f", str(manifest)], up], actions
            page.wait_for_timeout(1500)
            page.screenshot(path=str(OUT / "applied.png"))
            # A VM outside the model becomes a selectable, read-only resource.
            (fixture / "worker-state").write_text("running")
            page.wait_for_timeout(3500)
            click(100, 257)
            assert "worker" not in manifest.read_text()
            page.screenshot(path=str(OUT / "runtime-only.png"))
            server.terminate()
            server.wait(timeout=5)
            page.wait_for_timeout(2500)
            page.screenshot(path=str(OUT / "stale.png"))
            page.mouse.move(1311, 20)
            page.wait_for_timeout(1000)
            page.screenshot(path=str(OUT / "stale-tooltip.png"))
            assert not errors, errors
            browser.close()
        print("State/drift apply check passed.")
    finally:
        server.terminate()
        server.wait(timeout=5)
