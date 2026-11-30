#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright>=1.64.1,<2"]
# ///
"""Check both network layouts in the packaged browser app, without a backend.

Build with just web-build, then uv run scripts/check_network_layout.py.
Screenshots and exports are saved to artifacts/network-buses-check/.
"""
import argparse
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread
from xml.etree import ElementTree

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "artifacts/network-buses-check"
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--browser")
parser.add_argument("--dist", type=Path, default=ROOT / "dist")
args = parser.parse_args()
OUT.mkdir(parents=True, exist_ok=True)


class QuietHandler(SimpleHTTPRequestHandler):
    def log_message(self, *_args):
        pass


server = ThreadingHTTPServer(
    ("127.0.0.1", 0), partial(QuietHandler, directory=args.dist.resolve())
)
Thread(target=server.serve_forever, daemon=True).start()
try:
    with sync_playwright() as p:
        browser = p.chromium.launch(
            executable_path=args.browser, args=["--enable-unsafe-swiftshader"]
        )
        page = browser.new_page(viewport={"width": 1500, "height": 960})
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.on("console", lambda m: errors.append(m.text) if m.type == "error" else None)
        page.goto(f"http://127.0.0.1:{server.server_port}/?editor")
        page.wait_for_selector("#loading", state="detached")

        def click(x, y):
            page.mouse.click(x, y)
            page.wait_for_timeout(250)

        def drop(path):
            data = page.evaluate_handle(
                "([name,text])=>{const d=new DataTransfer();d.items.add(new File([text],name,{type:'application/yaml'}));return d;}",
                [path.name, path.read_text()],
            )
            page.dispatch_event("#vmctl-canvas", "drop", {"dataTransfer": data})
            page.wait_for_timeout(500)

        def export(name, focused=False):
            click(690 if focused else 590, 90)
            with page.expect_download() as download:
                click(75, 149)
            result = download.value
            assert result.failure() is None
            result.save_as(OUT / name)
            source = (OUT / name).read_bytes()
            ElementTree.fromstring(source)
            return source

        def mode(buses):
            click(720, 94)
            click(720, 158 if buses else 126)

        click(338, 33)  # Dismiss offline connection settings.
        drop(ROOT / "tests/fixtures/editor.yaml")
        compact = export("compact.svg")
        page.screenshot(path=str(OUT / "compact.png"))
        mode(True)
        buses = export("buses.svg")
        assert buses != compact
        assert float(ElementTree.fromstring(buses).get("height")) > float(
            ElementTree.fromstring(compact).get("height")
        )
        page.screenshot(path=str(OUT / "buses.png"))
        mode(False)
        assert export("compact-restored.svg") == compact
        mode(True)
        assert export("buses-restored.svg") == buses
        # Network selection in Resources, then focus and return to the overview.
        click(65, 385)
        click(470, 90)
        page.screenshot(path=str(OUT / "focused.png"))
        focused = export("focused.svg", focused=True)
        assert focused != buses
        click(470, 90)
        page.screenshot(path=str(OUT / "returned.png"))
        assert export("buses-after-focus.svg") == buses
        click(800, 94)  # Show all networks adds the single-VM storage network.
        all_networks = export("all-networks.svg")
        assert all_networks != buses
        page.screenshot(path=str(OUT / "all-networks.png"))
        click(800, 94)
        assert export("shared-restored.svg") == buses
        # The large fixture exercises singleton networks and upstream/rack tiers.
        drop(ROOT / "tests/fixtures/large-topology.yaml")
        # New documents retain the established default mode.
        large_compact = export("large-compact.svg")
        mode(True)
        large_buses = export("large-buses.svg")
        assert large_buses != large_compact
        page.screenshot(path=str(OUT / "large-buses.png"))
        click(800, 94)
        assert export("large-all-networks.svg") != large_buses
        page.screenshot(path=str(OUT / "large-all-networks.png"))
        click(800, 94)
        assert export("large-shared-restored.svg") == large_buses
        assert not errors, errors
        browser.close()
        print("Network layout browser check passed: switching, filtering, focus, exports, large topology.")
finally:
    server.shutdown()
    server.server_close()
