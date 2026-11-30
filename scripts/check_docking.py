#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright>=1.64.1,<2"]
# ///
"""Exercise shared panel docking and integrated terminal groups using controlled fixtures.
No real VMs are modified. The egui canvas uses a fixed 1500x960 viewport.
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
from editor_actions import open_selected_terminal

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "artifacts/docking-check"
OUT.mkdir(parents=True, exist_ok=True)
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--browser")

args = parser.parse_args()
with tempfile.TemporaryDirectory(prefix="vmctl-network-ui-") as directory:
    fixture = Path(directory)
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
            context = browser.new_context(viewport={"width":1500,"height":960}, permissions=["clipboard-read", "clipboard-write"])
            page = context.new_page()
            errors, starts, snapshots, closes = [], [], [], []
            shells, shell_output, inputs = {}, {}, []
            page.on("pageerror", lambda e: errors.append(str(e)))
            def response(r):
                if "/api/" not in r.url or not r.ok: return
                if r.request.method == "POST" and r.url.endswith("/network"): starts.append(r.json()["id"])
                if r.request.method == "GET" and "/api/network/" in r.url: snapshots.append(r.json())
                if r.request.method == "POST" and r.url.endswith("/close"): closes.append(r.url)
                if r.request.method == "POST" and r.url.endswith("/terminals"):
                    name = json.loads(r.request.post_data)["name"]
                    assert name not in shells, f"Duplicate session: {name}"
                    shells[name] = r.json()["id"]
                if "/api/terminals/" in r.url and "?after=" in r.url:
                    shell_output.setdefault(r.url.split("/terminals/")[1].split("?")[0], bytearray()).extend(r.json()["data"])
                if r.request.method == "POST" and r.url.endswith("/input"):
                    inputs.append((r.url, json.loads(r.request.post_data)))
            def finished(request):
                response(request.response())
            page.on("requestfinished", finished)
            page.goto(browser_url(origin, token, editor=True))
            page.wait_for_selector("#loading", state="detached")
            page.wait_for_timeout(2000)
            def click(x,y):
                page.mouse.click(x,y)
                page.wait_for_timeout(350)
            click(446,63)
            click(411,91)
            page.wait_for_timeout(1400)
            page.screenshot(path=str(OUT / "editor.png"))
            click(100,285)
            open_selected_terminal(page)
            page.wait_for_timeout(800)
            click(100,309)
            open_selected_terminal(page)
            page.wait_for_timeout(800)
            page.screenshot(path=str(OUT / "terminal-sessions.png"))
            # The right-hand session list switches the shell in Terminal. Drag an
            # existing session onto its right half to create an internal split.
            click(1000,793)
            page.mouse.move(1000,825)
            page.mouse.down()
            page.mouse.move(800,850,steps=20)
            page.wait_for_timeout(400)
            page.screenshot(path=str(OUT / "split-preview.png"))
            page.mouse.up()
            page.wait_for_timeout(700)
            page.screenshot(path=str(OUT / "split-shells.png"))
            def terminal_text(name, expected):
                for _ in range(80):
                    if expected in shell_output.get(shells.get(name), b""): return
                    page.wait_for_timeout(100)
                raise AssertionError((name, expected, shell_output))
            def type_in(x, text):
                click(x,850)
                page.keyboard.type(text)
                page.keyboard.press("Enter")
                page.wait_for_timeout(300)
            type_in(450,"left-shell")
            terminal_text("app",b"fixture:left-shell")
            type_in(800,"right-shell")
            terminal_text("worker",b"fixture:right-shell")
            page.keyboard.press("Control+c")
            terminal_text("worker",b"^C")
            assert b"right-shell" not in shell_output[shells["app"]]
            assert b"left-shell" not in shell_output[shells["worker"]]
            # Internal split dividers resize both PTYs independently.
            page.mouse.move(583,850)
            page.mouse.down()
            page.mouse.move(670,850,steps=15)
            page.mouse.up()
            page.wait_for_timeout(500)
            for name in ("app","worker"):
                sizes = [body["size"] for url,body in inputs if shells[name] in url and body.get("size")]
                assert len({size["cols"] for size in sizes}) >= 3, (name,sizes)
            # Resize both shells through their shared horizontal divider.
            page.mouse.move(700,700)
            page.mouse.down()
            page.mouse.move(700,500,steps=20)
            page.mouse.up()
            page.wait_for_timeout(700)
            for name in ("app","worker"):
                sizes = [body["size"] for url,body in inputs if shells[name] in url and body.get("size")]
                assert sizes[-1]["rows"] > sizes[0]["rows"], (name,sizes)
            page.screenshot(path=str(OUT / "resized-shells.png"))
            # Maximize temporarily; restore must retain the split and live sessions.
            page.mouse.dblclick(420,518,delay=100)
            page.wait_for_timeout(500)
            page.screenshot(path=str(OUT / "maximized-shell.png"))
            type_in(1000,"maximized-worker")
            terminal_text("worker",b"fixture:maximized-worker")
            click(130,104)
            page.screenshot(path=str(OUT / "restored-shells.png"))
            type_in(450,"restored-app")
            terminal_text("app",b"fixture:restored-app")
            type_in(800,"restored-worker")
            terminal_text("worker",b"fixture:restored-worker")
            # Move Network out of the bottom group, next to Topology.
            page.mouse.move(510,518)
            page.mouse.down()
            page.mouse.move(703,297,steps=20)
            page.wait_for_timeout(350)
            page.mouse.move(811,297,steps=10)
            page.wait_for_timeout(350)
            page.mouse.up()
            page.wait_for_timeout(500)
            page.screenshot(path=str(OUT / "network-redocked.png"))
            page.mouse.dblclick(750,108,delay=100)
            page.wait_for_timeout(500)
            page.screenshot(path=str(OUT / "network-maximized.png"))
            click(45,150)  # Start capture from the maximized panel.
            page.wait_for_timeout(1600)
            assert len(starts) == 1 and snapshots, (starts,snapshots)
            count = sum(link["packets"] for link in snapshots[-1]["links"])
            click(110,104)  # Restore its docked location.
            click(782,108)  # Hide the Network tab; capture keeps running.
            page.wait_for_timeout(1000)
            assert sum(link["packets"] for link in snapshots[-1]["links"]) > count
            assert not closes, closes
            # Reopen Network from the toolbar without creating another capture.
            click(780,63)
            page.wait_for_timeout(600)
            assert len(starts) == 1
            page.screenshot(path=str(OUT / "capture-reopened.png"))
            # Hide/reopen a terminal and keep the original session and history.
            click(464,518)
            click(100,309)
            open_selected_terminal(page)
            page.wait_for_timeout(500)
            page.screenshot(path=str(OUT / "shell-reopened.png"))
            # Reset layout remains recoverable after panels have been moved/hidden.
            click(847,63)
            page.screenshot(path=str(OUT / "panels-menu.png"))
            click(890,280)  # Reset layout.
            page.wait_for_timeout(500)
            page.screenshot(path=str(OUT / "reset-layout.png"))
            assert len(starts) == 1 and not closes
            click(100,285)
            open_selected_terminal(page)
            type_in(500,"reset-app")
            terminal_text("app",b"fixture:reset-app")
            sizes = [body["size"] for url,body in inputs if shells["app"] in url and body.get("size")]
            assert sizes[-1]["rows"] < 15, sizes
            # Drag Properties into the center tab group, demonstrating that sidebars
            # use the same docking implementation as terminals and operational panels.
            page.mouse.move(1145,108)
            page.mouse.down()
            page.mouse.move(703,397,steps=20)
            page.wait_for_timeout(500)
            page.mouse.up()
            page.wait_for_timeout(500)
            page.screenshot(path=str(OUT / "properties-redocked.png"))
            # Float Activity by dropping away from docking targets.
            page.mouse.move(330,718)
            page.mouse.down()
            page.mouse.move(450,300,steps=20)
            page.wait_for_timeout(400)
            page.mouse.up()
            page.wait_for_timeout(500)
            page.screenshot(path=str(OUT / "activity-floating.png"))
            # Redock the floating tab into the bottom group.
            page.mouse.move(486,322)
            page.mouse.down()
            page.mouse.move(900,820,steps=20)
            page.wait_for_timeout(400)
            page.mouse.up()
            page.wait_for_timeout(500)
            page.screenshot(path=str(OUT / "activity-redocked.png"))
            page.evaluate("window.dispatchEvent(new Event('onbeforeunload'))")
            saved = page.evaluate("localStorage.getItem('workspace_layout_v1')")
            assert saved and "Network" in saved and "Shell(" not in saved and "Window(" not in saved, saved
            assert set(shells) == {"app", "worker"}, shells
            assert not errors, errors
            page.remove_listener("requestfinished", finished)
            page.goto(browser_url(origin, token, editor=True))
            page.reload()
            page.wait_for_selector("#loading", state="detached")
            page.wait_for_timeout(1200)
            page.screenshot(path=str(OUT / "restored-on-reload.png"))
            assert not errors, errors
            browser.close()
        assert not (fixture / "actions").exists()
        print("Docking UI check passed.")
    finally:
        server.terminate()
        server.wait(timeout=5)
