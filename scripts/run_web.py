#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Build and supervise the browser UI and its owned backend (Python stdlib only)."""
import argparse
import json
import os
from pathlib import Path
import queue
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]


class Supervisor:
    def __init__(self):
        self.children = []
        self.signal = None

    def interrupted(self, signum, _frame):
        self.signal = signum

    def start(self, command, *, backend=False, stdout=None, label=None):
        if self.signal is not None:
            raise InterruptedError
        print(label or "+ " + " ".join(command), flush=True)
        child = subprocess.Popen(
            command, cwd=ROOT, env={**os.environ, "NO_COLOR": "true"},
            start_new_session=True, stdout=stdout, text=True,
        )
        self.children.append((child, backend))
        return child

    def wait(self, child):
        while child.poll() is None:
            if self.signal is not None:
                raise InterruptedError
            time.sleep(.05)
        if self.signal is not None:
            raise InterruptedError
        if child.returncode:
            raise subprocess.CalledProcessError(child.returncode, child.args)

    def close(self):
        # Backend gets its own graceful shutdown; build tools, Trunk, and Chrome
        # own process groups. Never discover or signal existing services.
        for child, backend in reversed(self.children):
            if child.poll() is None:
                self.send(child, signal.SIGTERM, backend)
        deadline = time.monotonic() + 8
        for child, backend in reversed(self.children):
            try:
                child.wait(timeout=max(0, deadline - time.monotonic()))
            except subprocess.TimeoutExpired:
                print("Forcing unresponsive child to exit.", file=sys.stderr)
                self.send(child, signal.SIGKILL, backend)
                child.wait()

    @staticmethod
    def send(child, signum, backend):
        try:
            if backend:
                child.send_signal(signum)
            else:
                os.killpg(child.pid, signum)
        except ProcessLookupError:
            pass


def run():
    parser = argparse.ArgumentParser(
        description=__doc__,
        usage="%(prog)s [-h] [--dev | --vulkan [--browser EXECUTABLE]] [STACK_YAML] [backend options]",
        allow_abbrev=False,
        epilog="The optional stack path and backend options are forwarded unchanged, "
               "e.g. vm.yaml --listen 127.0.0.1:8787. Repeatable --stack paths are also supported.",
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--dev", action="store_true", help="run Trunk with automatic rebuilds")
    mode.add_argument("--vulkan", action="store_true", help="open Chrome with ANGLE and compositor Vulkan enabled")
    parser.add_argument("--browser", help="Chromium executable for --vulkan (default: google-chrome)")
    args, backend_args = parser.parse_known_args()
    if args.browser and not args.vulkan:
        parser.error("--browser requires --vulkan")
    browser_executable = None
    if args.vulkan:
        browser_executable = shutil.which(args.browser or "google-chrome")
        if browser_executable is None:
            parser.error(f"browser {args.browser or 'google-chrome'!r} was not found; "
                         "select an installed Chromium browser with --browser chromium")
    supervisor = Supervisor()
    output_thread = None
    for signum in (signal.SIGINT, signal.SIGTERM):
        signal.signal(signum, supervisor.interrupted)
    try:
        # Ask Cargo so CARGO_TARGET_DIR and .cargo/config.toml work as expected.
        with tempfile.TemporaryFile() as output:
            supervisor.wait(supervisor.start(
                ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], stdout=output))
            output.seek(0)
            target = Path(json.load(output)["target_directory"])
        profile = [] if args.dev else ["--release"]
        supervisor.wait(supervisor.start(["cargo", "build", "--locked", "-p", "vmctl-vis-server", *profile]))
        if not args.dev:
            supervisor.wait(supervisor.start(["trunk", "build", "--release"]))
        binary = target / ("debug" if args.dev else "release") / "vmctl-vis-server"
        backend = supervisor.start(
            [str(binary), *([] if args.dev else ["--dist", str(ROOT / "dist")]), *backend_args],
            backend=True, stdout=subprocess.PIPE if args.vulkan else None)
        output = queue.Queue()
        if args.vulkan:
            # Read in a thread so incomplete output never blocks signal handling.
            def collect_output():
                with backend.stdout:
                    for line in backend.stdout:
                        output.put(line)
            output_thread = threading.Thread(target=collect_output, daemon=True)
            output_thread.start()
        browser = None
        services = [backend]
        if args.dev:
            services.append(supervisor.start(["trunk", "serve"]))
        while all(child.poll() is None for child in services):
            if supervisor.signal is not None:
                raise InterruptedError
            while not output.empty():
                line = output.get_nowait()
                print(line, end="", flush=True)
                if browser is None and line.startswith("Launcher: "):
                    cache = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache")
                    browser = supervisor.start([
                        browser_executable,
                        "--use-angle=vulkan", "--enable-features=Vulkan,VulkanFromANGLE",
                        f"--user-data-dir={cache / 'vmctl-vis' / 'chromium-vulkan'}",
                        "--no-first-run", "--no-default-browser-check",
                        f"--app={line.removeprefix('Launcher: ').strip()}",
                    ], label="Opening the app in Chrome with Vulkan. Press Ctrl+C to stop web services.")
            # Chrome can exit successfully after handing the window to an existing
            # instance of this dedicated profile. Keep serving until Ctrl+C.
            if browser is not None and browser.poll() not in (None, 0):
                raise RuntimeError(f"browser exited with status {browser.returncode}")
            time.sleep(.05)
        for child in services:
            if child.poll() is not None:
                supervisor.wait(child)
        return 0
    except InterruptedError:
        print("Stopping web services; deployed VMs are left running.", file=sys.stderr)
        return 128 + supervisor.signal
    except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
        print(f"Web runner: {error}", file=sys.stderr)
        return 1
    finally:
        supervisor.close()
        if output_thread is not None:
            output_thread.join(timeout=1)
            while not output.empty():
                print(output.get_nowait(), end="", flush=True)


if __name__ == "__main__":
    sys.exit(run())
