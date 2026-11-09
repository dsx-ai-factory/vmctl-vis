#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Verify the packaged site's CSP in Chromium."""
import argparse
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--browser", help="Path to a Chromium executable")
args = parser.parse_args()


class Handler(SimpleHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def do_GET(self):
        if self.path == "/probe.js":
            if self.headers.get("Host", "").startswith("localhost:"):
                body = b"window.crossOriginRan = true;"
            else:
                body = b"try { eval('window.evalRan = true'); } catch (_) { window.evalBlocked = true; }"
            self.send_response(200)
            self.send_header("Content-Type", "text/javascript")
            self.end_headers()
            self.wfile.write(body)
            return
        super().do_GET()


server = ThreadingHTTPServer(("127.0.0.1", 0), partial(Handler, directory=ROOT / "dist"))
Thread(target=server.serve_forever, daemon=True).start()
origin = f"http://127.0.0.1:{server.server_port}"
try:
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(executable_path=args.browser, args=["--enable-unsafe-swiftshader"])
        page = browser.new_page()

        def inject(route):
            response = route.fetch()
            html = response.text().replace(
                "</body>",
                '<script>window.injectedInline = true</script>'
                '<img src="/missing-csp-test-image" onerror="window.handlerRan = true">'
                '<script src="/probe.js"></script>'
                '<script src="http://localhost:' + str(server.server_port) + '/probe.js"></script></body>',
            )
            route.fulfill(response=response, body=html)

        page.route(origin + "/", inject)
        page.goto(origin + "/")
        page.wait_for_selector("#loading", state="detached", timeout=30000)
        assert page.evaluate("window.evalBlocked === true")
        assert page.evaluate("window.evalRan !== true && window.injectedInline !== true && "
                             "window.handlerRan !== true && window.crossOriginRan !== true")
        browser.close()
finally:
    server.shutdown()
    server.server_close()
