#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright>=1.64.1,<2"]
# ///
"""Verify backend file watching through the packaged browser editor.

Build the backend and browser first. No real VMs or host manifests are changed.
"""
import argparse
import json
import shutil
import subprocess
import tempfile
from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "artifacts/host-file-check"
OUT.mkdir(parents=True, exist_ok=True)
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--browser")
parser.add_argument("--dist", type=Path, default=ROOT / "dist")
args = parser.parse_args()

with tempfile.TemporaryDirectory(prefix="vmctl-watch-") as directory:
    fixture = Path(directory)
    vm = fixture / "vm"
    shutil.copy(ROOT / "crates/server/tests/fake_vm.py", vm)
    vm.chmod(0o755)
    manifest = fixture / "vm.yaml"
    original = "version: '0.6'\nname: lab\nnetworks:\n  lan: {}\nvms:\n  app:\n    image: fixture/app:latest\n    cpus: 2\n    nics:\n      - network: lan\n"
    manifest.write_text(original)
    (fixture / "manifest").write_text(str(manifest))
    (fixture / "state").write_text("running")
    server = subprocess.Popen([
        str(ROOT / "target/debug/vmctl-vis-server"), "--listen", "127.0.0.1:0",
        "--vm-bin", str(vm), "--dist", str(args.dist.resolve()),
    ], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        url = server.stdout.readline().strip().removeprefix("Launcher: ")
        with sync_playwright() as p:
            browser = p.chromium.launch(executable_path=args.browser, args=["--enable-unsafe-swiftshader"])
            page = browser.new_page(viewport={"width": 1500, "height": 960}, accept_downloads=True)
            errors, mutations, manifests, shells = [], [], [], []
            page.on("pageerror", lambda e: errors.append(str(e)))
            page.on("request", lambda r: mutations.append(r.url) if r.method == "POST" and r.url.endswith(("/apply", "/actions")) else None)
            page.on("request", lambda r: shells.append(r.url) if r.method == "POST" and r.url.endswith("/terminals") else None)
            page.on("response", lambda r: manifests.append(r.json()) if r.url.endswith("/manifest") and r.ok else None)
            page.goto(url)
            page.wait_for_selector("#loading", state="detached")
            page.wait_for_timeout(2500)

            def click(x, y):
                page.mouse.click(x, y)
                page.wait_for_timeout(250)

            def topology(name):
                click(80, 20)
                page.screenshot(path=str(OUT / "file-menu.png"))
                with page.expect_download(timeout=5000) as result:
                    click(130, 143)
                result.value.save_as(OUT / name)
                return json.loads((OUT / name).read_text())

            def settle():
                page.wait_for_timeout(3500)

            for point in [(80, 20), (140, 78), (323, 78)]:
                click(*point)
            settle()
            before = topology("before.json")
            assert manifests
            click(100, 233)  # app properties
            opened_shells = len(shells)
            page.screenshot(path=str(OUT / "before.png"))

            changed = original.replace("cpus: 2", "cpus: 8") + "  worker:\n    image: fixture/app:latest\n    nics:\n      - network: lan\n"
            replacement = fixture / ".save.yaml"
            replacement.write_text(changed)
            replacement.replace(manifest)
            settle()
            after = topology("after.json")
            assert len(after["nodes"]) > len(before["nodes"]), (before, after)
            assert any(n["name"] == "worker" for n in after["nodes"])
            assert any(n["name"] == "app" and any(f["value"] == "8" for f in n["fields"]) for n in after["nodes"])
            page.screenshot(path=str(OUT / "reloaded.png"))

            manifest.write_text("vms: [")
            settle()
            assert topology("invalid.json") == after
            page.screenshot(path=str(OUT / "invalid.png"))
            manifest.unlink()
            settle()
            assert topology("missing.json") == after
            manifest.write_text(changed)
            settle()
            assert topology("repaired.json") == after

            # Undo creates a local draft. An external edit must not replace it.
            page.keyboard.press("Control+z")
            page.wait_for_timeout(300)
            draft = topology("draft.json")
            assert draft == before
            manifest.write_text(changed.replace("cpus: 8", "cpus: 4"))
            settle()
            assert topology("conflict.json") == draft
            page.screenshot(path=str(OUT / "conflict.png"))
            # Reload from the conflict banner; the draft remains undoable.
            click(380, 945)
            settle()
            reloaded = topology("resolved.json")
            assert reloaded != draft
            assert any(n["name"] == "worker" for n in reloaded["nodes"])
            assert any(n["name"] == "app" and any(f["value"] == "4" for f in n["fields"]) for n in reloaded["nodes"])
            page.screenshot(path=str(OUT / "resolved.png"))
            assert not errors, errors
            assert not mutations, mutations
            assert len(shells) == opened_shells, "File reload reopened the selected VM's shell"
            assert not (fixture / "actions").exists()
            print("PASS: external atomic save, topology/properties reload, invalid/missing recovery, draft conflict and reload; no VM mutations")
            browser.close()
    finally:
        server.terminate()
        server.communicate(timeout=8)
