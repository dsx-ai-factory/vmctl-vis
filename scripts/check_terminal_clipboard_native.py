#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

# /// script
# requires-python = ">=3.11"
# dependencies = ["python-xlib>=0.33", "pillow>=13,<14"]
# ///
"""Check the desktop's system clipboard and real PTY input on an isolated X11 display.

Requires xdotool, xclip and cargo build --workspace. Start a disposable display
(e.g. Xephyr :97 -screen 1500x960 -nolisten tcp -ac), then pass --display :97.
No real VMs are modified.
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

from backend_connection import parse_launcher, auth_headers

from PIL import Image
from Xlib import X, display

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "artifacts/terminal-clipboard-native"
OUT.mkdir(parents=True, exist_ok=True)
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument(
    "--display",
    required=True,
    help="Disposable X11 display; the test sends real keyboard and pointer events",
)
args = parser.parse_args()
env = {
    **os.environ,
    "DISPLAY": args.display,
    "WINIT_UNIX_BACKEND": "x11",
    "GDK_BACKEND": "x11",
}
env.pop("WAYLAND_DISPLAY", None)
for tool in ["xdotool", "xclip"]:
    assert shutil.which(tool), f"Install {tool} first"


def xdo(*args):
    return subprocess.check_output(
        ["xdotool", *map(str, args)], env=env, text=True
    ).strip()


def screenshot(name):
    connection = display.Display(env["DISPLAY"])
    root = connection.screen().root
    geometry = root.get_geometry()
    image = root.get_image(0, 0, geometry.width, geometry.height, X.ZPixmap, 0xFFFFFFFF)
    Image.frombytes(
        "RGB", (geometry.width, geometry.height), image.data, "raw", "BGRX"
    ).save(OUT / name)
    connection.close()


def until(predicate):
    for _ in range(100):
        if predicate():
            return
        time.sleep(0.1)
    screenshot("failure.png")
    raise AssertionError("Desktop clipboard check timed out")


def key(shortcut):
    xdo("key", "--clearmodifiers", shortcut)
    time.sleep(0.3)


def click(x, y, button=1):
    xdo("mousemove", x, y, "click", button)
    time.sleep(0.3)


def clipboard(text):
    subprocess.run(
        ["xclip", "-selection", "clipboard"],
        input=text.encode(),
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        check=True,
    )


def copied():
    return subprocess.check_output(
        ["xclip", "-selection", "clipboard", "-o"], env=env, timeout=3
    ).decode()


with tempfile.TemporaryDirectory(prefix="vmctl-clipboard-native-") as directory:
    fixture = Path(directory)
    vm = fixture / "vm"
    source = (ROOT / "crates/server/tests/fake_vm.py").read_text()
    # Record the bytes at the PTY endpoint, independently of frontend handling.
    source = source.replace(
        "        char = os.read(0, 1)",
        "        char = os.read(0, 1)\n        with (root / f'input-{os.getpid()}').open('ab') as recorded: recorded.write(char)",
    )
    vm.write_text(source)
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
        ],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    desktop = None
    try:
        line = server.stdout.readline().strip()
        assert line.startswith("Launcher: "), line
        origin, token = parse_launcher(line.removeprefix("Launcher: "))

        def stacks_ready():
            with urlopen(
                Request(
                    origin + "/api/snapshot",
                    headers=auth_headers(token),
                ),
                timeout=5,
            ) as response:
                return json.load(response)["stacks"]

        until(stacks_ready)
        with (OUT / "desktop.log").open("w") as log:
            desktop = subprocess.Popen(
                [
                    str(ROOT / "target/debug/vmctl-vis"),
                    "--editor",
                    "--backend",
                    origin,
                ] + (["--backend-token", token] if token else []),
                env={
                    **env,
                    "XDG_DATA_HOME": str(fixture / "data"),
                    "XDG_CONFIG_HOME": str(fixture / "config"),
                },
                stdout=log,
                stderr=log,
            )
            window = xdo(
                "search", "--sync", "--onlyvisible", "--pid", desktop.pid
            ).splitlines()[0]
            xdo(
                "windowmove",
                window,
                0,
                0,
                "windowsize",
                window,
                1500,
                960,
                "windowfocus",
                window,
            )
            time.sleep(2)
            click(446, 63)
            click(411, 91)
            time.sleep(1.4)
            click(100, 285)
            key("ctrl+Return")
            until(lambda: (fixture / "shell-pid").exists())
            first = (fixture / "shell-pid").read_text()
            time.sleep(0.5)

            def received(pid):
                path = fixture / f"input-{pid}"
                return path.read_bytes() if path.exists() else b""

            def expect_input(pid, text, action):
                start = len(received(pid))
                action()
                until(lambda: len(received(pid)) >= start + len(text))
                time.sleep(0.3)
                assert received(pid)[start:] == text, (received(pid)[start:], text)

            click(500, 870)
            xdo(
                "mousemove",
                319,
                791,
                "mousedown",
                1,
                "mousemove",
                468,
                791,
                "sleep",
                0.2,
                "mouseup",
                1,
            )
            time.sleep(0.3)
            for shortcut in ["ctrl+c", "ctrl+shift+c"]:
                clipboard("sentinel")
                before = received(first)
                key(shortcut)
                until(lambda: copied() == "Fixture shell ready")
                assert received(first) == before
            screenshot("selection.png")
            clipboard("sentinel")
            click(450, 810, 3)
            click(475, 821)
            until(lambda: copied() == "Fixture shell ready")
            expect_input(first, b"\x03", lambda: (key("Escape"), key("ctrl+c")))
            for shortcut in ["ctrl+v", "ctrl+shift+v", "shift+Insert"]:
                clipboard("héllo界\r\nnext\n")
                expect_input(
                    first,
                    "héllo界\rnext\r".encode(),
                    lambda shortcut=shortcut: key(shortcut),
                )
            clipboard("menu")
            expect_input(first, b"menu", lambda: (click(450, 850, 3), click(475, 883)))
            key("ctrl+c")
            clipboard("toolbar")
            expect_input(
                first, b"toolbar", lambda: (click(1078, 753), click(1110, 800))
            )
            key("ctrl+c")
            click(1055, 793)
            until(lambda: (fixture / "shell-pid").read_text() != first)
            second = (fixture / "shell-pid").read_text()
            time.sleep(0.5)
            before = received(first)
            click(740, 870)
            clipboard("right-pane")
            expect_input(second, b"right-pane", lambda: key("ctrl+shift+v"))
            assert received(first) == before
            before = received(second)
            click(430, 870)
            clipboard("left-pane")
            expect_input(first, b"left-pane", lambda: key("ctrl+v"))
            assert received(second) == before
            screenshot("split-paste.png")
        print(
            "Desktop clipboard passed: system clipboard copy/paste, shortcuts, menus, Unicode, Ctrl+C, and split focus."
        )
    finally:
        for process in [desktop, server]:
            if process:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
