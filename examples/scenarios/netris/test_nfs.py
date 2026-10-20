"""Local control-flow checks. No network, mount, or guest operations run."""
from contextlib import ExitStack, redirect_stdout
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import nfs


class NfsLifecycleTests(unittest.TestCase):
    def run_probe(self, expect, errors=(), cleanup_error=False, source='10.123.0.9'):
        events = []
        output = io.StringIO()
        mounted = False
        errors = iter(errors)

        def connect(*args, **kwargs):
            events.append('connect')
            error = next(errors, None)
            if error:
                raise error
            class Connection:
                def __enter__(self): return self
                def __exit__(self, *args): pass
            return Connection()

        def command(args, **kwargs):
            nonlocal mounted
            events.append(args[0])
            code, stderr = 0, ''
            if args[0] == 'mount':
                mounted = expect == 'allow'
                if not mounted:
                    code, stderr = 1, 'No route to host'
            elif args[0] == 'mountpoint':
                code = 0 if mounted else 32
            elif args[0] == 'umount':
                if cleanup_error:
                    raise subprocess.CalledProcessError(1, args)
                mounted = False
            return subprocess.CompletedProcess(args, code, '', stderr)

        with tempfile.TemporaryDirectory() as directory, ExitStack() as stack:
            mount = Path(directory) / 'mount'
            mount.mkdir()
            stack.enter_context(patch.object(sys, 'argv', [
                'nfs.py', expect, '--host', '1', '--server', '198.18.250.20',
                '--cidr', '10.123.0.8/29', '--source', '10.123.0.9',
                '--attempts', '4' if expect == 'deny' else '1']))
            stack.enter_context(patch.object(nfs.subprocess, 'check_output', side_effect=[
                json.dumps([{'prefsrc': source, 'gateway': '10.123.0.8', 'dev': 'eth0'}]),
                json.dumps([{'ifname': 'lo'}, {'ifname': 'eth0'}])]))
            stack.enter_context(patch.object(nfs.subprocess, 'run', side_effect=command))
            stack.enter_context(patch.object(nfs.socket, 'create_connection', side_effect=connect))
            stack.enter_context(patch.object(nfs.tempfile, 'mkdtemp', return_value=str(mount)))
            stack.enter_context(patch.object(nfs.time, 'sleep'))
            stack.enter_context(redirect_stdout(output))
            try:
                nfs.main()
            except Exception as error:
                return events, output.getvalue(), error
            self.assertFalse(mount.exists())
        return events, output.getvalue(), None

    def test_completion_requires_child_exit_and_unmount(self):
        events, output, error = self.run_probe('allow')
        self.assertIsNone(error)
        self.assertLess(events.index('python3'), events.index('umount'))
        self.assertIn('Demo I/O      STOPPED', output)
        self.assertIn('Demo mount    REMOVED', output)
        _, output, error = self.run_probe('allow', cleanup_error=True)
        self.assertIsInstance(error, subprocess.CalledProcessError)
        self.assertNotIn('STOPPED', output)
        self.assertNotIn('REMOVED', output)

    def test_deny_retries_are_bounded_and_every_attempt_must_fail(self):
        events, output, error = self.run_probe('deny', errors=[TimeoutError()] * 4)
        self.assertIsNone(error)
        self.assertEqual(events.count('connect'), 4)
        self.assertIn('NFS TCP attempt 4/4   BLOCKED', output)
        self.assertIn('Cross-VPC isolation   PASS', output)
        for errors in [[TimeoutError(), None], [ConnectionRefusedError()]]:
            _, output, error = self.run_probe('deny', errors=errors)
            self.assertIsInstance(error, RuntimeError)
            self.assertNotIn('isolation   PASS', output)

    def test_filter_source_must_match_actual_route(self):
        events, _, error = self.run_probe('allow', source='10.123.0.10')
        self.assertIsInstance(error, RuntimeError)
        self.assertNotIn('connect', events)


if __name__ == '__main__':
    unittest.main()
