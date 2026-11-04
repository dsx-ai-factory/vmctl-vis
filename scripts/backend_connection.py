# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Connection helpers for backend checks and profiling scripts."""
from urllib.parse import parse_qs, urlencode, urlsplit


def parse_launcher(url):
    parts = urlsplit(url)
    return f"{parts.scheme}://{parts.netloc}", parse_qs(parts.fragment).get("token", [""])[0]


def auth_headers(token):
    return {"Authorization": "Bearer " + token} if token else {}


def browser_url(origin, token, *, editor=False):
    return origin + "/" + ("?editor" if editor else "") + (
        "#" + urlencode({"token": token}) if token else ""
    )
