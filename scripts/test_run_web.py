#!/usr/bin/env python3
"""Process-level web runner regressions, without compiling or touching VMs."""
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
STUB = r'''#!/usr/bin/env python3
import json, os, signal, sys, time
from pathlib import Path
root = Path(os.environ['RUNNER_FIXTURE'])
role = Path(sys.argv[0]).name
if role == 'cargo' and sys.argv[1] == 'metadata':
    print(json.dumps({'target_directory': str(root / 'target')}))
    sys.exit(0)
if role == 'cargo': role = 'build'
if role == 'vmctl-viz-server': role = 'backend'
if role == 'trunk' and sys.argv[1] == 'build': role = 'package'
(root / (role + '.pid')).write_text(str(os.getpid()))
(root / (role + '.args')).write_text(json.dumps(sys.argv[1:]))
if role == os.environ.get('FAIL_ROLE'): sys.exit(17)
if role in ('build', 'package') and role != os.environ.get('HANG_ROLE'): sys.exit(0)
def stop(sig, frame):
    (root / (role + '.stopped')).write_text(str(sig))
    sys.exit(0)
signal.signal(signal.SIGINT, stop)
signal.signal(signal.SIGTERM, stop)
(root / (role + '.ready')).touch()
while True: time.sleep(.1)
'''


class RunnerTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="web-runner-test-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        for name in ["bin/cargo", "bin/trunk", "target/debug/vmctl-viz-server", "target/release/vmctl-viz-server"]:
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(STUB)
            path.chmod(0o755)
        self.log = tempfile.TemporaryFile(mode="w+")
        self.addCleanup(self.log.close)
        self.runner = None
        self.addCleanup(self.cleanup_processes)

    def cleanup_processes(self):
        if self.runner is not None and self.runner.poll() is None:
            self.runner.send_signal(signal.SIGTERM)
            self.runner.wait(timeout=10)
        for file in self.root.glob("*.pid"):
            pid = int(file.read_text())
            try:
                # Only clean up the disposable executables in this test directory.
                if str(self.root).encode() in Path(f"/proc/{pid}/cmdline").read_bytes():
                    os.kill(pid, signal.SIGKILL)
            except FileNotFoundError:
                pass

    def start(self, *args, **env):
        self.runner = subprocess.Popen([sys.executable, str(ROOT / "scripts/run_web.py"), *args],
            env={**os.environ, "PATH": str(self.root / "bin") + os.pathsep + os.environ["PATH"],
                 "RUNNER_FIXTURE": str(self.root), **env},
            stdout=self.log, stderr=self.log, start_new_session=True)

    def ready(self, role):
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            if (self.root / (role + ".ready")).exists():
                return
            if self.runner.poll() is not None:
                self.log.seek(0)
                self.fail(self.log.read())
            time.sleep(.02)
        self.fail(f"{role} did not start")

    def assert_stopped(self, *roles):
        for role in roles:
            self.assertTrue((self.root / (role + ".stopped")).exists(), role)
            pid = int((self.root / (role + ".pid")).read_text())
            self.assertFalse(Path(f"/proc/{pid}").exists(), f"{role} not reaped")

    def test_dev_ctrl_c_stops_both_owned_services(self):
        self.start("--dev", "/fixture/path with spaces.yaml", "--listen", "127.0.0.1:9876")
        self.ready("backend")
        self.ready("trunk")
        os.killpg(self.runner.pid, signal.SIGINT)
        self.assertEqual(self.runner.wait(timeout=10), 130)
        self.assert_stopped("backend", "trunk")
        self.assertEqual(json.loads((self.root / "backend.args").read_text()),
                         ["/fixture/path with spaces.yaml", "--listen", "127.0.0.1:9876"])

    def test_packaged_stack_arguments_are_forwarded(self):
        args = ["/fixture/path with spaces.yaml", "--stack", "/fixture/another stack.yaml"]
        self.start(*args)
        self.ready("backend")
        self.assertEqual(json.loads((self.root / "backend.args").read_text()),
                         ["--dist", str(ROOT / "dist"), *args])

    def test_packaged_term_stops_backend(self):
        self.start()
        self.ready("backend")
        self.runner.terminate()
        self.assertEqual(self.runner.wait(timeout=10), 143)
        self.assert_stopped("backend")
        self.assertEqual(json.loads((self.root / "backend.args").read_text()), ["--dist", str(ROOT / "dist")])
        self.assertFalse((self.root / "trunk.pid").exists())

    def test_frontend_failure_stops_backend(self):
        self.start("--dev", FAIL_ROLE="trunk")
        self.assertEqual(self.runner.wait(timeout=10), 1)
        # Failure can occur before the backend has installed a handler.
        pid = int((self.root / "backend.pid").read_text())
        self.assertFalse(Path(f"/proc/{pid}").exists())

    def test_backend_failure_stops_frontend(self):
        self.start("--dev", FAIL_ROLE="backend")
        self.assertEqual(self.runner.wait(timeout=10), 1)
        if (self.root / "trunk.pid").exists():
            pid = int((self.root / "trunk.pid").read_text())
            self.assertFalse(Path(f"/proc/{pid}").exists())

    def test_interrupt_during_build_never_starts_services(self):
        self.start("--dev", HANG_ROLE="build")
        self.ready("build")
        self.runner.send_signal(signal.SIGINT)
        self.assertEqual(self.runner.wait(timeout=10), 130)
        self.assert_stopped("build")
        self.assertFalse((self.root / "backend.pid").exists())


if __name__ == "__main__":
    unittest.main()
