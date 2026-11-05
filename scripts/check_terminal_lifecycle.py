#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright>=1.64.1,<2"]
# ///
"""Exercise terminal exit, close, retry, splitting, and connection races with real PTYs.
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
OUT = ROOT / "artifacts/terminal-lifecycle"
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
            errors, opened, closes, create_statuses, inputs = [], [], set(), [], []
            output, names = {}, {}
            page.on("pageerror", lambda e: errors.append(str(e)))
            def finished(request):
                r = request.response()
                if not r or "/api/" not in r.url: return
                if request.method == "POST" and r.url.endswith("/terminals"):
                    create_statuses.append(r.status)
                    if r.ok:
                        sid = r.json()["id"]
                        opened.append(sid)
                        names[sid] = json.loads(request.post_data)["name"]
                if not r.ok: return
                if "/api/terminals/" in r.url:
                    sid = r.url.split("/terminals/")[1].split("/")[0].split("?")[0]
                    if r.url.endswith("/close"): closes.add(sid)
                    elif r.url.endswith("/input"): inputs.append((sid, json.loads(request.post_data)))
                    elif "?after=" in r.url: output.setdefault(sid, bytearray()).extend(r.json()["data"])
            page.on("requestfinished", finished)
            def until(predicate, label):
                for _ in range(100):
                    if predicate(): return
                    page.wait_for_timeout(100)
                page.screenshot(path=str(OUT / "failure.png"))
                raise AssertionError((label, opened, closes, create_statuses, output, errors))
            def click(x, y):
                page.mouse.click(x, y)
                page.wait_for_timeout(250)
            def type_line(text, x=None):
                if x is not None: click(x, 870)
                page.keyboard.type(text)
                page.keyboard.press("Enter")
            def ready(previous):
                until(lambda: len(opened) > previous and b"Fixture shell ready" in output.get(opened[-1], b""), "new shell ready")
                return opened[-1]
            def contains(sid, text):
                until(lambda: text in output.get(sid, b""), text)
            page.goto(browser_url(origin, token, editor=True))
            page.wait_for_selector("#loading", state="detached")
            page.wait_for_timeout(2000)
            click(446, 63)
            click(411, 91)
            page.wait_for_timeout(1400)
            click(100, 285)
            open_selected_terminal(page)
            first = ready(0)
            # The inline split button starts another independent shell for the same VM.
            click(1055, 793)
            second = ready(1)
            assert names[first] == names[second] == "app" and first != second
            type_line("left-instance", 450)
            contains(first, b"fixture:left-instance")
            type_line("right-instance", 750)
            contains(second, b"fixture:right-instance")
            assert b"right-instance" not in output[first] and b"left-instance" not in output[second]
            # Delete belongs to the PTY while its screen is focused, never to the row.
            page.keyboard.press("Delete")
            page.keyboard.press("Control+c")
            contains(second, b"^C")
            assert second not in closes
            page.screenshot(path=str(OUT / "same-vm-split.png"))
            type_line("exit")
            until(lambda: second in closes, "clean exit closes the backend session")
            type_line("survivor-focus")
            contains(first, b"fixture:survivor-focus")
            page.screenshot(path=str(OUT / "after-exit.png"))
            click(1078, 793)  # Trash closes a running terminal.
            until(lambda: first in closes, "trash closes running shell")
            # A failed exit keeps its diagnostic output, but releases its PTY slot.
            previous = len(opened)
            click(100, 285)
            open_selected_terminal(page)
            failed = ready(previous)
            type_line("exit 7", 500)
            contains(failed, b"fixture exit 7")
            until(lambda: failed in closes, "failed exit releases backend slot")
            count = len(create_statuses)
            click(950, 793)
            page.wait_for_timeout(300)
            assert len(create_statuses) == count, "selecting an exited row must not reconnect"
            page.screenshot(path=str(OUT / "failed-exit.png"))
            page.keyboard.press("Delete")
            page.wait_for_timeout(300)
            page.screenshot(path=str(OUT / "failed-exit-removed.png"))
            # Keyboard Delete also closes a running row; the toolbar remains available.
            previous = len(opened)
            click(100, 285)
            open_selected_terminal(page)
            keyboard = ready(previous)
            click(950, 793)
            page.keyboard.press("Delete")
            until(lambda: keyboard in closes, "Delete closes selected row")
            previous = len(opened)
            click(100, 285)
            open_selected_terminal(page)
            toolbar = ready(previous)
            click(1031, 753)
            until(lambda: toolbar in closes, "toolbar closes shell")
            # A failed creation remains removable, and selecting it does not retry.
            def fail(route): route.fulfill(status=503, content_type="application/json", body=json.dumps({"error":"fixture connection failed"}))
            page.route("**/api/stacks/*/terminals", fail)
            count = len(create_statuses)
            click(100, 285)
            open_selected_terminal(page)
            until(lambda: len(create_statuses) > count, "failed connection")
            click(950, 793)
            page.wait_for_timeout(300)
            assert len(create_statuses) == count + 1
            page.screenshot(path=str(OUT / "failed-connection.png"))
            click(450, 787)  # Close terminal is offered beside Relaunch after failure.
            page.unroute("**/api/stacks/*/terminals", fail)
            # Close while connecting, then reopen the same VM before the old reply.
            pending = []
            def hold(route):
                if pending:
                    route.continue_()
                    return
                reply = route.fetch()
                pending.append((route, reply, reply.json()["id"]))
            page.route("**/api/stacks/*/terminals", hold)
            click(100, 285)
            open_selected_terminal(page)
            until(lambda: pending, "held creation response")
            delayed = pending[0][2]
            click(1078, 793)
            previous = len(opened)
            click(100, 285)
            open_selected_terminal(page)
            current = ready(previous)
            pending[0][0].fulfill(response=pending[0][1])
            page.unroute("**/api/stacks/*/terminals", hold)
            until(lambda: delayed in closes, "late session is closed")
            type_line("after-cancel", 500)
            contains(current, b"fixture:after-cancel")
            assert current not in closes
            page.screenshot(path=str(OUT / "connection-race.png"))
            # Repeated exit/reopen cycles must release the old backend sessions.
            for _ in range(5):
                type_line("exit", 500)
                until(lambda: current in closes, "exit frees slot")
                previous = len(opened)
                click(100, 285)
                open_selected_terminal(page)
                current = ready(previous)
            # Relaunch an exited instance explicitly and retain its position.
            type_line("exit 7", 500)
            until(lambda: current in closes, "exit before relaunch")
            previous = len(opened)
            click(350, 787)
            current = ready(previous)
            type_line("relaunched", 500)
            contains(current, b"fixture:relaunched")
            click(1078, 793)
            until(lambda: current in closes, "final close")
            # Keep eight shells alive at once. A series of open/close cycles
            # alone cannot catch a fixed limit shared by all frontend windows.
            simultaneous = []
            for index in range(8):
                previous = len(opened)
                if index == 0:
                    click(100, 285)
                    open_selected_terminal(page)
                else:
                    click(869, 753)  # + creates a new instance.
                sid = ready(previous)
                simultaneous.append(sid)
                type_line(f"simultaneous-{index}", 500)
                contains(sid, f"fixture:simultaneous-{index}".encode())
            for index, sid in enumerate(simultaneous):
                assert sid not in closes and api(f"/terminals/{sid}")["running"]
                assert output[sid].count(b"fixture:simultaneous-") == 1
            page.screenshot(path=str(OUT / "eight-simultaneous-terminals.png"))
            for sid in reversed(simultaneous):
                click(1031, 753)
                until(lambda: sid in closes, "close simultaneous shell")
            assert set(opened) <= closes, (opened, closes)
            assert create_statuses.count(503) == 1 and all(s in (200, 503) for s in create_statuses), create_statuses
            assert not errors, errors
            page.screenshot(path=str(OUT / "all-closed.png"))
            page.remove_listener("requestfinished", finished)
            browser.close()
        assert not (fixture / "actions").exists()
        print("Terminal lifecycle check passed.")
    finally:
        server.terminate()
        server.wait(timeout=5)
