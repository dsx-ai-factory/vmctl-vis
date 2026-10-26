"""Local lifecycle checks. No guest, mount, or network operations run."""
from contextlib import ExitStack, redirect_stdout
import io
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import nfs


class NfsLifecycleTests(unittest.TestCase):
    def run_probe(self, expect, cleanup_error=False, stream_error=False, mount_error=b'No route to host'):
        events = []
        output = io.StringIO()
        is_mounted = False

        def command(argv, **kwargs):
            nonlocal is_mounted
            events.append(argv[0])
            if argv[0] == 'mount':
                self.assertIn('softerr', argv[argv.index('-o') + 1].split(','))
                if expect == 'deny':
                    raise subprocess.CalledProcessError(1, argv, stderr=mount_error)
                is_mounted = True
            if argv[0] == 'umount':
                if cleanup_error:
                    raise subprocess.CalledProcessError(1, argv)
                is_mounted = False
            return ''

        def stream(*args):
            events.append('readers')
            if stream_error:
                raise RuntimeError('dd failed')

        with tempfile.TemporaryDirectory() as directory, ExitStack() as stack:
            mount = Path(directory) / 'mount'
            mount.mkdir()
            stack.enter_context(patch.object(sys, 'argv', [
                'nfs.py', expect, '--host', '1', '--server', '198.18.250.20',
                '--cidr', '10.123.0.8/29', '--source', '10.123.0.9']))
            stack.enter_context(patch.object(nfs.signal, 'signal'))
            stack.enter_context(patch.object(nfs, 'validate_route', return_value=('10.123.0.9', '10.123.0.8')))
            stack.enter_context(patch.object(nfs, 'command', side_effect=command))
            stack.enter_context(patch.object(nfs, 'mounted', side_effect=lambda _: is_mounted))
            stack.enter_context(patch.object(nfs, 'read_stream', side_effect=stream))
            stack.enter_context(patch.object(nfs, 'connection_burst'))
            stack.enter_context(patch.object(nfs.tempfile, 'mkdtemp', return_value=str(mount)))
            stack.enter_context(redirect_stdout(output))
            try:
                nfs.main()
            except Exception as error:
                return events, output.getvalue(), error
            self.assertFalse(mount.exists())
        return events, output.getvalue(), None

    def test_completion_requires_reader_exit_and_unmount(self):
        events, output, error = self.run_probe('allow')
        self.assertIsNone(error)
        self.assertLess(events.index('readers'), events.index('rm'))
        self.assertLess(events.index('rm'), events.index('umount'))
        self.assertIn('Test I/O      STOPPED', output)
        self.assertIn('Test mount    REMOVED', output)
        _, output, error = self.run_probe('allow', cleanup_error=True)
        self.assertIsInstance(error, subprocess.CalledProcessError)
        self.assertNotIn('STOPPED', output)
        self.assertNotIn('REMOVED', output)

    def test_failed_reader_still_cleans_its_file_and_mount(self):
        events, output, error = self.run_probe('allow', stream_error=True)
        self.assertIsInstance(error, RuntimeError)
        self.assertIn('rm', events)
        self.assertIn('umount', events)
        self.assertNotIn('PASS', output)

    def test_burst_requires_every_connection_to_be_network_blocked(self):
        with redirect_stdout(io.StringIO()), patch.object(nfs.socket, 'create_connection', side_effect=TimeoutError()) as connect:
            result = nfs.connection_burst('192.0.2.2', '192.0.2.1', 0.05, 4)
        self.assertEqual(result, {'attempts': 4, 'blocked': 4, 'connected': 0})
        self.assertEqual(connect.call_count, 4)
        for error in (ConnectionRefusedError(), None):
            with redirect_stdout(io.StringIO()), patch.object(nfs.socket, 'create_connection', side_effect=error):
                with self.assertRaisesRegex(RuntimeError, 'TCP isolation check failed'):
                    nfs.connection_burst('192.0.2.2', '192.0.2.1', 0.05, 4)

    def test_mount_cleanup_precedes_isolation_pass(self):
        _, output, error = self.run_probe('deny')
        self.assertIsNone(error)
        self.assertLess(output.index('Test mount    REMOVED'), output.index('Cross-VPC isolation   PASS'))

    def test_mount_timeout_passes_but_generic_io_and_permission_errors_do_not(self):
        _, output, error = self.run_probe('deny', mount_error=b'mount.nfs4: Connection timed out')
        self.assertIsNone(error)
        self.assertIn('Cross-VPC isolation   PASS', output)
        for message in (b'mount.nfs4: Input/output error', b'mount.nfs4: Permission denied'):
            with self.subTest(message=message):
                _, output, error = self.run_probe('deny', mount_error=message)
                self.assertIsInstance(error, RuntimeError)
                self.assertNotIn('Cross-VPC isolation   PASS', output)

    def test_timed_out_command_is_reaped(self):
        children = []
        popen = subprocess.Popen
        def spawn(*args, **kwargs):
            child = popen(*args, **kwargs)
            children.append(child)
            return child
        with patch.object(nfs.subprocess, 'Popen', side_effect=spawn):
            with self.assertRaises(subprocess.TimeoutExpired):
                nfs.command([sys.executable, '-c', 'import time; time.sleep(30)'], timeout=0.1)
        self.assertEqual(len(children), 1)
        self.assertIsNotNone(children[0].poll())

    def test_dd_creates_exclusive_file_and_reads_with_direct_io(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(nfs, 'TENANT', {}), redirect_stdout(io.StringIO()):
            target = Path(directory) / 'data'
            nfs.create_file(target, 16)
            self.assertEqual(target.stat().st_size, 16 * 1024**2)
            with self.assertRaises(subprocess.CalledProcessError):
                nfs.create_file(target, 16)
            total = nfs.read_stream(target, 0.15, 2, 16)
            self.assertGreaterEqual(total, 32 * 1024**2)


if __name__ == '__main__':
    unittest.main()
