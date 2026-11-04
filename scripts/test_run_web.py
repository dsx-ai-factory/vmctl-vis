#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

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
LAUNCHER_URL = "http://127.0.0.1:43219/"
STUB = r'''#!/usr/bin/env python3
import json, os, signal, sys, time
from pathlib import Path
root = Path(os.environ['RUNNER_FIXTURE'])
role = Path(sys.argv[0]).name
if role == 'cargo' and sys.argv[1] == 'metadata':
    print(json.dumps({'target_directory': str(root / 'target')}))
    sys.exit(0)
if role == 'cargo': role = 'build'
if role == 'vmctl-vis-server': role = 'backend'
if role in ('google-chrome', 'chromium'): role = 'browser'
if role == 'trunk' and sys.argv[1] == 'build': role = 'package'
(root / (role + '.pid')).write_text(str(os.getpid()))
(root / (role + '.args')).write_text(json.dumps(sys.argv[1:]))
(root / (role + '.executable')).write_text(sys.argv[0])
if role == os.environ.get('FAIL_ROLE'): sys.exit(17)
if role in ('build', 'package') and role != os.environ.get('HANG_ROLE'): sys.exit(0)
def stop(sig, frame):
    (root / (role + '.stopped')).write_text(str(sig))
    sys.exit(0)
signal.signal(signal.SIGINT, stop)
signal.signal(signal.SIGTERM, stop)
(root / (role + '.ready')).touch()
if role == os.environ.get('EXIT_ROLE'): sys.exit(0)
if role == 'backend':
    while os.environ.get('WAIT_LAUNCHER') and not (root / 'publish-launcher').exists():
        time.sleep(.02)
    print('Backend is ready.', flush=True)
    print('Launcher: ' + os.environ['LAUNCHER_URL'], flush=True)
    print('Development UI: http://127.0.0.1:8080/#token=dev-token', flush=True)
while True: time.sleep(.1)
'''


class RunnerTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="web-runner-test-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        for name in ["bin/cargo", "bin/trunk", "bin/google-chrome", "bin/chromium",
                     "target/debug/vmctl-vis-server", "target/release/vmctl-vis-server"]:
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
                 "RUNNER_FIXTURE": str(self.root), "LAUNCHER_URL": LAUNCHER_URL,
                 "XDG_CACHE_HOME": str(self.root / "cache with spaces"), **env},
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

    def test_vulkan_waits_for_launcher_and_opens_app(self):
        args = ["/fixture/path with spaces.yaml", "--listen", "127.0.0.1:0"]
        self.start("--vulkan", *args, WAIT_LAUNCHER="1")
        self.ready("backend")
        self.assertFalse((self.root / "browser.pid").exists())
        (self.root / "publish-launcher").touch()
        self.ready("browser")
        self.assertEqual(json.loads((self.root / "backend.args").read_text()),
                         ["--dist", str(ROOT / "dist"), *args])
        self.assertEqual(json.loads((self.root / "browser.args").read_text()), [
            "--use-angle=vulkan", "--enable-features=Vulkan,VulkanFromANGLE",
            f"--user-data-dir={self.root / 'cache with spaces' / 'vmctl-vis' / 'chromium-vulkan'}",
            "--no-first-run", "--no-default-browser-check", f"--app={LAUNCHER_URL}",
        ])
        self.runner.send_signal(signal.SIGINT)
        self.assertEqual(self.runner.wait(timeout=10), 130)
        self.assert_stopped("backend", "browser")
        self.log.seek(0)
        self.assertIn("Backend is ready.", self.log.read())

    def test_vulkan_preserves_opt_in_token(self):
        url = LAUNCHER_URL + "#token=fixture-token%2B123"
        self.start("--vulkan", "--require-token", LAUNCHER_URL=url)
        self.ready("browser")
        self.assertEqual(json.loads((self.root / "backend.args").read_text()),
                         ["--dist", str(ROOT / "dist"), "--require-token"])
        self.assertIn("--app=" + url, json.loads((self.root / "browser.args").read_text()))

    def test_vulkan_custom_browser(self):
        self.start("--vulkan", "--browser", "chromium")
        self.ready("browser")
        self.assertEqual(Path((self.root / "browser.executable").read_text()).name, "chromium")

    def test_vulkan_browser_failure_stops_backend(self):
        self.start("--vulkan", FAIL_ROLE="browser")
        self.assertEqual(self.runner.wait(timeout=10), 1)
        self.assert_stopped("backend")

    def test_vulkan_browser_handoff_keeps_backend_running(self):
        self.start("--vulkan", EXIT_ROLE="browser")
        self.ready("browser")
        pid = int((self.root / "browser.pid").read_text())
        deadline = time.monotonic() + 5
        while Path(f"/proc/{pid}").exists() and time.monotonic() < deadline:
            time.sleep(.02)
        self.assertFalse(Path(f"/proc/{pid}").exists())
        self.assertIsNone(self.runner.poll())
        self.runner.terminate()
        self.assertEqual(self.runner.wait(timeout=10), 143)
        self.assert_stopped("backend")

    def test_vulkan_missing_browser_fails_before_building(self):
        self.start("--vulkan", "--browser", str(self.root / "missing-browser"))
        self.assertEqual(self.runner.wait(timeout=10), 2)
        self.assertFalse((self.root / "build.pid").exists())
        self.assertFalse((self.root / "backend.pid").exists())

    def test_vulkan_interrupt_while_waiting_for_launcher(self):
        self.start("--vulkan", WAIT_LAUNCHER="1")
        self.ready("backend")
        self.runner.send_signal(signal.SIGINT)
        self.assertEqual(self.runner.wait(timeout=10), 130)
        self.assert_stopped("backend")
        self.assertFalse((self.root / "browser.pid").exists())


if __name__ == "__main__":
    unittest.main()
