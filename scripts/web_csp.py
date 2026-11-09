#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Pin Trunk's generated inline scripts in the packaged page's CSP."""
import base64
import hashlib
from html.parser import HTMLParser
import os
from pathlib import Path


MARKER = "__VMCTL_SCRIPT_HASHES__"


class InlineScripts(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=False)
        self.current = None
        self.scripts = []

    def handle_starttag(self, tag, attrs):
        if tag == "script" and not any(name == "src" for name, _ in attrs):
            if self.current is not None:
                raise ValueError("nested script element")
            self.current = []

    def handle_data(self, data):
        if self.current is not None:
            self.current.append(data)

    def handle_endtag(self, tag):
        if tag == "script" and self.current is not None:
            self.scripts.append("".join(self.current))
            self.current = None


def apply_policy(html):
    if html.count(MARKER) != 1:
        raise ValueError("expected exactly one CSP script hash placeholder")
    # Trunk rewrites live-reload settings per response. Move the variable base
    # into a meta tag so that the script itself remains stable when hashed.
    if "{{__TRUNK_WS_BASE__}}" in html:
        for quote in ("'", "`", '"'):
            html = html.replace(f"{quote}{{{{__TRUNK_ADDRESS__}}}}{quote}", "window.location.host")
            html = html.replace(
                f"{quote}{{{{__TRUNK_WS_BASE__}}}}{quote}",
                "document.querySelector('meta[name=trunk-ws-base]').content",
            )
        if "{{__TRUNK_WS_BASE__}}" in html or "{{__TRUNK_ADDRESS__}}" in html:
            raise ValueError("unrecognized Trunk live-reload script")
        if "</head>" not in html:
            raise ValueError("expected a head element in Trunk output")
        html = html.replace(
            "</head>", '<meta name="trunk-ws-base" content="{{__TRUNK_WS_BASE__}}"></head>', 1
        )
    parser = InlineScripts()
    parser.feed(html)
    parser.close()
    if parser.current is not None or not parser.scripts:
        raise ValueError("expected complete inline scripts in Trunk output")
    hashes = []
    for script in parser.scripts:
        digest = hashlib.sha256(script.encode("utf-8")).digest()
        hashes.append("'sha256-" + base64.b64encode(digest).decode("ascii") + "'")
    return html.replace(MARKER, " ".join(hashes))


if __name__ == "__main__":
    page = Path(os.environ["TRUNK_STAGING_DIR"]) / "index.html"
    page.write_text(apply_policy(page.read_text(encoding="utf-8")), encoding="utf-8")
