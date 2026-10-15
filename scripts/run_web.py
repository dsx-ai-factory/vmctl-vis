#!/usr/bin/env python3
"""Build and supervise the browser UI and its owned backend (Python stdlib only)."""
import argparse
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


class Supervisor:
    def __init__(self):
        self.children = []
        self.signal = None

    def interrupted(self, signum, _frame):
        self.signal = signum

    def start(self, command, *, backend=False, stdout=None):
        if self.signal is not None:
            raise InterruptedError
        print("+ " + " ".join(command), flush=True)
        child = subprocess.Popen(
            command, cwd=ROOT, env={**os.environ, "NO_COLOR": "true"},
            start_new_session=True, stdout=stdout,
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
        # Backend gets its own graceful shutdown; build tools and Trunk own
        # disposable process groups. Never discover or signal existing services.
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
        usage="%(prog)s [-h] [--dev] [STACK_YAML] [backend options]",
        epilog="The optional stack path and backend options are forwarded unchanged, "
               "e.g. vm.yaml --listen 127.0.0.1:8787. Repeatable --stack paths are also supported.",
    )
    parser.add_argument("--dev", action="store_true", help="run Trunk with automatic rebuilds")
    args, backend_args = parser.parse_known_args()
    supervisor = Supervisor()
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
        supervisor.wait(supervisor.start(["cargo", "build", "--locked", "-p", "vmctl-viz-server", *profile]))
        if not args.dev:
            supervisor.wait(supervisor.start(["trunk", "build", "--release"]))
        binary = target / ("debug" if args.dev else "release") / "vmctl-viz-server"
        backend = supervisor.start([str(binary), *([] if args.dev else ["--dist", str(ROOT / "dist")]), *backend_args], backend=True)
        services = [backend]
        if args.dev:
            services.append(supervisor.start(["trunk", "serve"]))
        while all(child.poll() is None for child in services):
            if supervisor.signal is not None:
                raise InterruptedError
            time.sleep(.05)
        for child in services:
            if child.poll() is not None:
                supervisor.wait(child)
        return 0
    except InterruptedError:
        print("Stopping web services; deployed VMs are left running.", file=sys.stderr)
        return 128 + supervisor.signal
    except (OSError, subprocess.CalledProcessError) as error:
        print(f"Web runner: {error}", file=sys.stderr)
        return 1
    finally:
        supervisor.close()


if __name__ == "__main__":
    sys.exit(run())
