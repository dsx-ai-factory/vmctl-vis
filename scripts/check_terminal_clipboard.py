#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright>=1.64.1,<2"]
# ///
"""Exercise real browser clipboard events and PTY input, without touching real VMs.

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
OUT = ROOT / "artifacts/terminal-clipboard"
OUT.mkdir(parents=True, exist_ok=True)
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--browser")
args = parser.parse_args()

with tempfile.TemporaryDirectory(prefix="vmctl-clipboard-") as directory:
    fixture = Path(directory)
    vm = fixture / "vm"
    shutil.copy(ROOT / "crates/server/tests/fake_vm.py", vm)
    vm.chmod(0o755)
    manifest = fixture / "vm.yaml"
    manifest.write_text(
        "version: '0.6'\nname: lab\nnetworks:\n  lan: {}\nvms:\n  app:\n    image: fixture\n    nics:\n      - network: lan\n"
    )
    (fixture / "manifest").write_text(str(manifest))
    (fixture / "state").write_text("running")
    server = subprocess.Popen(
        [
            str(ROOT / "target/debug/vmctl-vis-server"),
            "--listen",
            "127.0.0.1:0",
            "--vm-bin",
            str(vm),
            "--dist",
            str(ROOT / "dist"),
        ],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    try:
        line = server.stdout.readline().strip()
        assert line.startswith("Launcher: "), line
        origin, token = parse_launcher(line.removeprefix("Launcher: "))

        def api(path):
            with urlopen(
                Request(
                    origin + "/api" + path, headers=auth_headers(token)
                ),
                timeout=5,
            ) as response:
                return json.load(response)

        deadline = time.monotonic() + 10
        while not api("/snapshot")["stacks"]:
            assert time.monotonic() < deadline
            time.sleep(0.1)
        with sync_playwright() as p:
            browser = p.chromium.launch(
                executable_path=args.browser, args=["--enable-unsafe-swiftshader"]
            )
            context = browser.new_context(
                viewport={"width": 1500, "height": 960},
                permissions=["clipboard-read", "clipboard-write"],
            )
            page = context.new_page()
            errors, opened, inputs = [], [], []
            outputs = {}
            page.on("pageerror", lambda error: errors.append(str(error)))

            def finished(request):
                response = request.response()
                if not response or not response.ok:
                    return
                if request.method == "POST" and response.url.endswith("/terminals"):
                    opened.append(response.json()["id"])
                if "/api/terminals/" not in response.url:
                    return
                sid = response.url.split("/terminals/")[1].split("/")[0].split("?")[0]
                if response.url.endswith("/input"):
                    inputs.append((sid, bytes(json.loads(request.post_data)["data"])))
                elif "?after=" in response.url:
                    outputs.setdefault(sid, bytearray()).extend(response.json()["data"])

            page.on("requestfinished", finished)

            def until(predicate):
                for _ in range(150):
                    if predicate():
                        return
                    page.wait_for_timeout(100)
                page.screenshot(path=str(OUT / "failure.png"))
                raise AssertionError((opened, inputs[-10:], outputs, errors))

            def click(x, y, **kwargs):
                page.mouse.click(x, y, **kwargs)
                page.wait_for_timeout(250)

            def received(sid, start):
                return b"".join(
                    data for target, data in inputs[start:] if target == sid
                )

            def expect_input(sid, text, action):
                start = len(inputs)
                action()
                until(lambda: len(received(sid, start)) >= len(text))
                page.wait_for_timeout(350)
                assert received(sid, start) == text, (received(sid, start), text)
                assert all(target == sid or not data for target, data in inputs[start:])

            def clipboard(text):
                page.evaluate("text => navigator.clipboard.writeText(text)", text)

            def paste(sid, text, shortcut="Control+v"):
                clipboard(text)
                expect_input(
                    sid,
                    text.replace("\r\n", "\n").replace("\n", "\r").encode(),
                    lambda: page.keyboard.press(shortcut),
                )

            def select_ready():
                page.mouse.move(319, 791)
                page.mouse.down()
                page.mouse.move(468, 791, steps=15)
                page.mouse.up()
                page.wait_for_timeout(300)

            def copy(shortcut):
                clipboard("sentinel")
                start = len(inputs)
                page.keyboard.press(shortcut)
                until(
                    lambda: (
                        page.evaluate("navigator.clipboard.readText()")
                        == "Fixture shell ready"
                    )
                )
                page.wait_for_timeout(250)
                assert not received(first, start), inputs[start:]

            page.goto(browser_url(origin, token, editor=True))
            page.wait_for_selector("#loading", state="detached")
            page.wait_for_timeout(2000)
            click(446, 63)
            click(411, 91)
            page.wait_for_timeout(1400)
            click(100, 285)
            open_selected_terminal(page)
            until(
                lambda: opened and b"Fixture shell ready" in outputs.get(opened[0], b"")
            )
            first = opened[0]
            click(500, 870)
            select_ready()
            copy("Control+c")
            copy("Control+Shift+c")
            page.screenshot(path=str(OUT / "selection.png"))
            # Context-menu copying uses the same selection.
            clipboard("sentinel")
            click(450, 810, button="right")
            click(475, 821)
            until(
                lambda: (
                    page.evaluate("navigator.clipboard.readText()")
                    == "Fixture shell ready"
                )
            )
            # Escape dismisses selection without sending ESC to the shell.
            expect_input(
                first,
                b"\x03",
                lambda: (
                    page.keyboard.press("Escape"),
                    page.keyboard.press("Control+c"),
                ),
            )
            for shortcut in ["Control+v", "Control+Shift+v", "Shift+Insert"]:
                paste(first, "héllo界\r\nsecond\n", shortcut)
            # Context-menu paste and toolbar paste work without a key event.
            clipboard("context-menu")

            def menu_paste():
                click(450, 850, button="right")
                click(475, 883)

            expect_input(first, b"context-menu", menu_paste)
            page.keyboard.press("Control+c")
            page.wait_for_timeout(300)
            clipboard("toolbar")

            def toolbar_paste():
                click(1078, 753)
                click(1110, 800)

            expect_input(first, b"toolbar", toolbar_paste)
            page.keyboard.press("Control+c")
            page.wait_for_timeout(300)
            # A real clipboard paste larger than the old silent 64 KiB limit.
            paste(first, "x" * 70_000)
            page.keyboard.press("Control+c")
            page.wait_for_timeout(300)
            # Clipboard input in a split goes only to the focused session.
            click(1055, 793)
            until(
                lambda: (
                    len(opened) == 2
                    and b"Fixture shell ready" in outputs.get(opened[1], b"")
                )
            )
            second = opened[1]
            click(740, 870)
            paste(second, "right-pane\n")
            click(430, 870)
            paste(first, "left-pane\n")
            # Delayed clipboard reads retain their originating pane.
            page.evaluate("""() => {
                window.clipboardRead = navigator.clipboard.readText.bind(navigator.clipboard);
                window.finishPastes = [];
                navigator.clipboard.readText = () => new Promise(resolve => window.finishPastes.push(resolve));
            }""")
            start = len(inputs)
            page.keyboard.press("Control+Shift+v")
            page.keyboard.press("Control+Shift+v")
            page.wait_for_function("window.finishPastes.length === 2")
            click(740, 870)
            page.evaluate("window.finishPastes[1]('second')")
            page.wait_for_timeout(300)
            assert not received(first, start)
            page.evaluate("window.finishPastes[0]('first')")
            until(lambda: received(first, start) == b"firstsecond")
            assert not received(second, start)
            page.evaluate(
                "() => { navigator.clipboard.readText = window.clipboardRead; }"
            )
            # A denied clipboard read never injects Ctrl+V into the PTY;
            # normal browser paste remains available without read permission.
            page.evaluate(
                "() => { navigator.clipboard.readText = () => Promise.reject(new Error('denied')); }"
            )
            start = len(inputs)
            page.keyboard.press("Control+Shift+v")
            page.wait_for_timeout(500)
            assert not received(second, start)
            paste(second, "fallback")
            page.evaluate(
                "() => { navigator.clipboard.readText = window.clipboardRead; }"
            )
            page.screenshot(path=str(OUT / "split-paste.png"))
            assert not errors, errors
            page.remove_listener("requestfinished", finished)
            browser.close()
        print(
            "Terminal clipboard passed: selection, shortcuts, menus, Unicode, large paste, split focus, and denied clipboard fallback."
        )
    finally:
        server.terminate()
        try:
            server.wait(timeout=5)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait()
