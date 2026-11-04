#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""A small three-tier application: HTTP frontend, API, and SQLite service."""
import json
import os
import sqlite3
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.error import URLError
from urllib.request import urlopen

ROLE = os.environ["ROLE"]
UPSTREAM = {"frontend": "http://10.109.0.30:8080", "app": "http://10.109.1.10:8080"}

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path not in ("/", "/healthz"):
            self.send_error(404)
            return
        try:
            if ROLE == "database":
                with sqlite3.connect("/srv/data/visits.db", timeout=5) as db:
                    db.execute("CREATE TABLE IF NOT EXISTS visits (id INTEGER PRIMARY KEY, count INTEGER NOT NULL)")
                    db.execute("INSERT OR IGNORE INTO visits VALUES (1, 0)")
                    if self.path == "/":
                        db.execute("UPDATE visits SET count = count + 1 WHERE id = 1")
                    value = {"visits": db.execute("SELECT count FROM visits WHERE id = 1").fetchone()[0]}
            else:
                with urlopen(UPSTREAM[ROLE] + self.path, timeout=3) as response:
                    value = json.load(response)
                value[ROLE] = "ok"
            body = (json.dumps(value) + "\n").encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        except (URLError, TimeoutError, OSError, ValueError, sqlite3.Error) as error:
            self.log_error("upstream or database unavailable: %s", error)
            self.send_error(503, "Dependency unavailable")

ThreadingHTTPServer(("0.0.0.0", 8080), Handler).serve_forever()
