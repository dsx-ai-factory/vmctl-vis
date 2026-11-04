#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright>=1.64,<2"]
# ///
"""Exercise a packaged browser app, including real uploads and artifact downloads.

Build with `just web-build`, install Chromium with
`uv run --with 'playwright>=1.64,<2' playwright install chromium`, then run
`uv run scripts/check_web.py`. Use --browser to select an installed Chromium.
Screenshots and downloaded artifacts are saved under artifacts/web-check/.

The editor is an egui canvas. Click coordinates intentionally use a fixed
1500x960 viewport; assertions inspect real downloads, not internal app state.
The temporary server hosts the site under /dist/ to test subdirectory loading.
Use --dist to test another packaged directory (still served beneath its name).
"""

import argparse
import json
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread
from urllib.parse import quote

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "artifacts/web-check"
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument(
    "--browser",
    help="Path to a Chromium executable (defaults to Playwright's installed browser)",
)
parser.add_argument(
    "--dist", type=Path, default=ROOT / "dist", help="Packaged site directory"
)
args = parser.parse_args()
args.dist = args.dist.resolve()
if not (args.dist / "index.html").is_file():
    parser.error("Build the browser app first with `just web-build`.")
OUT.mkdir(parents=True, exist_ok=True)


class QuietHandler(SimpleHTTPRequestHandler):
    def log_message(self, *_args):
        pass


server = ThreadingHTTPServer(
    ("127.0.0.1", 0), partial(QuietHandler, directory=args.dist.parent)
)
Thread(target=server.serve_forever, daemon=True).start()
origin = f"http://127.0.0.1:{server.server_port}"
url = f"{origin}/{quote(args.dist.name)}/?editor"
try:
    with sync_playwright() as p:
        browser = p.chromium.launch(
            executable_path=args.browser, args=["--enable-unsafe-swiftshader"]
        )
        page = browser.new_page(
            viewport={"width": 1500, "height": 960},
            device_scale_factor=1,
            accept_downloads=True,
        )
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.on(
            "console",
            lambda message: (
                errors.append(message.text) if message.type == "error" else None
            ),
        )
        requests = []
        page.on("request", lambda request: requests.append(request))
        # Keep file editing isolated from live infrastructure while permitting
        # the default connection's read-only snapshot polling.
        page.route(origin + "/api/snapshot", lambda route: route.fulfill(json={
            "observed_at": 0, "age_seconds": 0, "stacks": [], "warnings": [],
        }))
        page.goto(url)
        page.wait_for_selector("#loading", state="detached")
        page.wait_for_timeout(300)

        def click(x, y):
            page.mouse.click(x, y, delay=50)
            page.wait_for_timeout(200)
            # Downloads can fire before egui paints the closed dialog. Wait for
            # the renderer before clicking the next menu on a busy CI runner.
            page.evaluate(
                "() => new Promise(resolve => requestAnimationFrame("
                "() => requestAnimationFrame(resolve)))"
            )

        def drop(name, text):
            data = page.evaluate_handle(
                """([name,text])=>{const d=new DataTransfer();d.items.add(new File([text],name,{type:'application/yaml'}));return d;}""",
                [name, text],
            )
            page.dispatch_event("#vmctl-canvas", "drop", {"dataTransfer": data})
            page.wait_for_timeout(400)

        def download_yaml(name):
            page.keyboard.press("Control+s")
            page.wait_for_timeout(200)
            page.screenshot(path=str(OUT / "yaml-export-dialog.png"))
            return download_at(53, 124, name)

        def download_json(name):
            click(80, 20)  # File
            return download_at(130, 170, name)  # Topology JSON

        def download_at(x, y, name):
            try:
                with page.expect_download(timeout=15000) as result:
                    click(x, y)
            except Exception:
                page.screenshot(path=str(OUT / f"failed-{name}.png"))
                raise
            d = result.value
            assert d.failure() is None
            d.save_as(OUT / name)
            print(
                "download",
                d.suggested_filename,
                (OUT / name).stat().st_size,
                flush=True,
            )
            return (OUT / name).read_bytes()

        page.screenshot(path=str(OUT / "before-open.png"))
        # Exercise the actual file chooser, not a JS import hook.
        with page.expect_file_chooser() as chooser:
            click(80, 20)
            click(120, 52)
            page.screenshot(path=str(OUT / "after-open.png"))
        chooser.value.set_files(ROOT / "tests/fixtures/editor.yaml")
        page.wait_for_timeout(500)
        page.screenshot(path=str(OUT / "imported.png"))
        y = download_yaml("demo.edited.yaml")
        assert b"name: lab" in y
        t = json.loads(download_json("demo.json"))
        assert len(t["nodes"]) == 12 and len(t["edges"]) == 15
        # Invalid imports must preserve the existing graph/document.
        drop("broken.yaml", "vms: [")
        page.screenshot(path=str(OUT / "invalid.png"))
        assert json.loads(download_json("after-invalid.json")) == t
        # Modal geometry for diagram export.
        click(590, 90)
        page.screenshot(path=str(OUT / "export-dialog.png"))
        svg = download_at(75, 149, "demo.svg")
        assert b"<svg" in svg and b"<text" not in svg
        click(590, 90)
        click(120, 70)
        click(105, 132)
        page.screenshot(path=str(OUT / "png-dialog.png"))
        png = download_at(75, 175, "demo.png")
        assert png.startswith(b"\x89PNG\r\n\x1a\n")
        click(590, 90)
        click(120, 70)
        click(105, 163)
        page.screenshot(path=str(OUT / "mermaid-dialog.png"))
        mmd = download_at(75, 149, "demo.mmd")
        assert b"flowchart" in mmd
        # Edit the stack name, then try replacing the dirty document.
        click(1330, 180)
        page.keyboard.press("Control+a")
        # Commit each character in a separate UI pass so the undo assertion
        # below does not depend on Chromium's event batching or renderer speed.
        for character in "browser-edited":
            page.keyboard.type(character)
            page.evaluate(
                "() => new Promise(resolve => requestAnimationFrame("
                "() => requestAnimationFrame(resolve)))"
            )
        page.keyboard.press("Tab")
        drop(
            "controllers.yaml",
            (ROOT / "tests/fixtures/controllers.yaml").read_text(),
        )
        page.screenshot(path=str(OUT / "unsaved.png"))
        click(505, 506)  # Keep editing.
        # It must retain the edit and not silently replace it with the dropped stack.
        edited = json.loads(download_json("kept.json"))
        assert edited["name"] == "browser-edited"
        assert len(edited["nodes"]) == len(t["nodes"])
        assert len(edited["edges"]) == len(t["edges"])
        # Stack settings must preserve resources, and the same-frame topology
        # update must also handle both keyboard history paths.
        page.keyboard.press("Control+z")
        page.wait_for_timeout(200)
        undone = json.loads(download_json("undone.json"))
        assert undone["name"] == "browser-edite"  # One keystroke is one edit.
        assert len(undone["nodes"]) == len(t["nodes"])
        assert len(undone["edges"]) == len(t["edges"])
        page.keyboard.press("Control+y")
        page.wait_for_timeout(200)
        assert json.loads(download_json("redone.json")) == edited
        drop(
            "controllers.yaml",
            (ROOT / "tests/fixtures/controllers.yaml").read_text(),
        )
        saved = download_at(640, 506, "before-replace.yaml")
        assert b"name: browser-edited" in saved
        page.wait_for_timeout(500)
        controller = json.loads(download_json("controllers.json"))
        assert controller["name"] == "nico-fabric-demo-controllers"
        drop("nico-dpf.yaml", (ROOT / "tests/fixtures/large-topology.yaml").read_text())
        large = json.loads(download_json("nico-dpf.json"))
        assert len(large["nodes"]) > len(controller["nodes"])
        page.screenshot(path=str(OUT / "large-stack.png"))
        print("large topology", len(large["nodes"]), len(large["edges"]))
        print("errors", errors)
        assert not errors, errors
        assert all(
            request.method == "GET" and (
                request.url.startswith(url.split("?")[0])
                or request.url == origin + "/api/snapshot"
            )
            for request in requests
        ), "Unexpected network access"
        print(
            "Browser smoke test passed: picker, drop, all downloads, invalid input, unsaved changes, large stack."
        )
        browser.close()
finally:
    server.shutdown()
    server.server_close()
