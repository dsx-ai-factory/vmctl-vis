#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Exercise real backend signal handling with fake VM, PTY, and capture children."""
import argparse
import json
import os
from pathlib import Path
import selectors
import shutil
import signal
import subprocess
import tempfile
import time
import urllib.request

from backend_connection import parse_launcher, auth_headers

ROOT = Path(__file__).resolve().parents[1]


def until(check, seconds=5):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = check()
        if value:
            return value
        time.sleep(.02)
    raise AssertionError("Timed out waiting for fixture")


def check_shutdown(binary, signum, group):
    with tempfile.TemporaryDirectory(prefix="vmctl-viz-shutdown-") as directory:
        fixture = Path(directory)
        manifest = fixture / "vm.yaml"
        manifest.write_text("version: '0.6'\nname: lab\nnetworks:\n  lan: {}\nvms:\n  app:\n    image: fixture/app:latest\n")
        (fixture / "manifest").write_text(str(manifest))
        (fixture / "state").write_text("running")
        for marker in ["hang", "ignore-term"]:
            (fixture / marker).touch()
        for source, name in [("fake_vm.py", "vm"), ("fake_tcpdump.py", "capture")]:
            shutil.copy(ROOT / "crates/server/tests" / source, fixture / name)
            (fixture / name).chmod(0o755)
        (fixture / "capture-metadata.json").write_text(json.dumps({"app": {
            "nics": [{"network_name": "lan", "network_id": "n1", "mac": "02:00:00:00:00:01"}],
            "runtime": {"nics": [{"network_id": "n1", "namespace_pid": "backend"}]},
        }}))
        with tempfile.TemporaryFile(mode="w+") as errors:
            server = subprocess.Popen([
                str(binary), "--listen", "127.0.0.1:0", "--vm-bin", str(fixture / "vm"),
                "--capture-bin", str(fixture / "capture"),
            ], stdout=subprocess.PIPE, stderr=errors, text=True, start_new_session=True)
            pids = []
            try:
                with selectors.DefaultSelector() as ready:
                    ready.register(server.stdout, selectors.EVENT_READ)
                    assert ready.select(5), "Backend did not start"
                url = server.stdout.readline().strip().removeprefix("Launcher: ")
                endpoint, token = parse_launcher(url)

                def request(route, body=None):
                    req = urllib.request.Request(endpoint + "/api" + route,
                        data=None if body is None else json.dumps(body).encode(),
                        headers={**auth_headers(token), "Content-Type": "application/json"})
                    with urllib.request.urlopen(req, timeout=3) as response:
                        return json.load(response)

                stack = until(lambda: request("/snapshot")["stacks"])[0]["id"]
                request(f"/stacks/{stack}/terminals", {"name": "app", "size": {"rows": 24, "cols": 80}})
                request(f"/stacks/{stack}/network", {})
                request(f"/stacks/{stack}/actions", {"action": "restart"})
                for name in ["shell-pid", "br-lan.pid", "action-pid"]:
                    until(lambda: (fixture / name).exists() and (fixture / name).read_text().strip())
                    pids.append(int((fixture / name).read_text()))
                # The fixture installs SIGTERM-ignore before reporting readiness.
                started = time.monotonic()
                if group:
                    os.killpg(server.pid, signum)
                else:
                    server.send_signal(signum)
                assert server.wait(timeout=8) == 0, "Backend did not shut down cleanly"
                elapsed = time.monotonic() - started
                for pid in pids:
                    assert not Path(f"/proc/{pid}").exists(), f"Child {pid} was not reaped"
                errors.seek(0)
                assert "Operation interrupted" in errors.read()
                assert (fixture / "state").read_text() == "running"
                assert len((fixture / "actions").read_text().splitlines()) == 1, "Restart continued after shutdown"
                print(f"PASS {signal.Signals(signum).name} to {'process group' if group else 'backend'}: all children reaped in {elapsed:.2f}s; VM state preserved")
            except BaseException:
                errors.seek(0)
                print(errors.read())
                raise
            finally:
                if server.poll() is None:
                    server.kill()
                    server.wait(timeout=3)
                for pid in pids:
                    try:
                        if str(fixture).encode() in Path(f"/proc/{pid}/cmdline").read_bytes():
                            os.kill(pid, signal.SIGKILL)
                    except (FileNotFoundError, ProcessLookupError):
                        pass
                server.stdout.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", type=Path, default=ROOT / "target/debug/vmctl-viz-server")
    args = parser.parse_args()
    for signum, group in [(signal.SIGINT, False), (signal.SIGINT, True), (signal.SIGTERM, False)]:
        check_shutdown(args.server.resolve(), signum, group)
