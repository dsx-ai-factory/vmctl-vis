"""Manual bundle dispatch, mount ownership, root-squashed reads, and shell setup."""
from contextlib import redirect_stdout
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
sys.path.append(str(HERE.parent / 'netris'))
import build_manual
import install_manual
import manual_traffic


class ManualTests(unittest.TestCase):
    def test_stat_and_reads_use_tenant_permissions(self):
        mount = Path('/mnt/test')
        with patch.object(manual_traffic.nfs, 'command', return_value=str(1024**3)) as command, \
                patch.object(manual_traffic.nfs, 'read_stream') as read:
            manual_traffic.read_existing_file(mount, 5, 2)
        command.assert_called_once_with(['stat', '-c', '%s', str(mount / manual_traffic.READ_FILE)], tenant=True)
        read.assert_called_once_with(mount / manual_traffic.READ_FILE, 5, 2, 1024, chunk_mib=128)

    def test_chunked_reads_limit_each_dd_and_count_completed_bytes(self):
        children = []
        popen = subprocess.Popen
        def spawn(argv, **kwargs):
            self.assertIn('count=1', argv)
            child = popen(argv, **kwargs)
            children.append(child)
            return child
        with tempfile.TemporaryDirectory() as temporary:
            target = Path(temporary) / 'data'
            target.write_bytes(bytes(2 * 1024 * 1024))
            with patch.object(manual_traffic.nfs, 'TENANT', {}), \
                    patch.object(manual_traffic.nfs.subprocess, 'Popen', side_effect=spawn), \
                    redirect_stdout(io.StringIO()):
                total = manual_traffic.nfs.read_stream(target, .15, 2, 2, chunk_mib=1)
            self.assertTrue(children)
            self.assertEqual(total, len(children) * 1024 * 1024)
            self.assertTrue(all(child.poll() == 0 for child in children))

    def test_unmount_refuses_another_source(self):
        with tempfile.TemporaryDirectory() as temporary:
            state = Path(temporary) / 'state.json'
            state.write_text(json.dumps({'mount': '/mnt/' + manual_traffic.PREFIX + 'test'}))
            with patch.object(Path, 'exists', return_value=True), \
                    patch.object(manual_traffic.nfs, 'mounted', return_value=True), \
                    patch.object(manual_traffic.nfs, 'command', return_value='other:/export') as command:
                with self.assertRaisesRegex(RuntimeError, 'another NFS source'):
                    manual_traffic.unmount(state)
                self.assertEqual(command.call_count, 1)
                self.assertEqual(command.call_args.args[0][0], 'findmnt')

    def test_unmount_refuses_unowned_path(self):
        with tempfile.TemporaryDirectory() as temporary:
            state = Path(temporary) / 'state.json'
            state.write_text(json.dumps({'mount': '/mnt/preexisting'}))
            with patch.object(manual_traffic.nfs, 'command') as command:
                with self.assertRaisesRegex(RuntimeError, 'Invalid saved mount'):
                    manual_traffic.unmount(state)
                command.assert_not_called()

    def test_stale_missing_mount_clears_only_its_state(self):
        with tempfile.TemporaryDirectory() as temporary, redirect_stdout(io.StringIO()):
            state = Path(temporary) / 'state.json'
            state.write_text(json.dumps({'mount': '/mnt/' + manual_traffic.PREFIX + 'missing-test'}))
            with patch.object(manual_traffic.nfs, 'command') as command:
                manual_traffic.unmount(state)
                command.assert_not_called()
                self.assertFalse(state.exists())

    def test_mount_probe_cleans_up_and_rejects_unrelated_failures(self):
        for failure, allowed in [(subprocess.TimeoutExpired('mount', 15), True),
                                 (subprocess.CalledProcessError(1, 'mount', stderr=b'Permission denied'), False),
                                 (None, False)]:
            with self.subTest(failure=failure), patch.object(manual_traffic.tempfile, 'mkdtemp', return_value='/mnt/test'), \
                    patch.object(manual_traffic.nfs, 'mount_export', side_effect=failure), \
                    patch.object(manual_traffic.nfs, 'mounted', return_value=False), \
                    patch.object(manual_traffic.nfs, 'cleanup') as cleanup, redirect_stdout(io.StringIO()):
                if allowed:
                    manual_traffic.mount_test('198.18.250.10')
                else:
                    with self.assertRaises(RuntimeError):
                        manual_traffic.mount_test('198.18.250.10')
                cleanup.assert_called_once_with(Path('/mnt/test'), None)

    def test_bundle_and_guest_install_preserve_history_and_bashrc(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            bundle = root / 'bundle'
            manifest = build_manual.build(bundle, json.loads((HERE / 'networks.json').read_text()))
            self.assertEqual(len(manifest['commands']), 18)
            self.assertEqual(len({c['vm'] for c in manifest['commands']}), 6)
            for path in bundle.glob('*/*.sh'):
                subprocess.run(['bash', '-n', str(path)], check=True)
                if path.parent.name == 'vm':
                    source = path.read_text().split("<<'VMCTL_DEMO_PY'\n", 1)[1].rsplit('\nVMCTL_DEMO_PY', 1)[0]
                    compile(source, str(path), 'exec')
            commands = [c for c in manifest['commands'] if c['vm'].endswith('host-1')]
            home = root / 'home'
            home.mkdir()
            (home / '.bashrc').write_text('# existing configuration\n')
            (home / '.profile').write_text('. "$HOME/.bashrc"\nexport PATH="$HOME/bin:$PATH"\n')
            (home / 'bin').mkdir()
            shadow = home / 'bin/host1-storage1-read'
            shadow.write_text('#!/bin/sh\nprintf "wrong script\\n"\n')
            shadow.chmod(0o755)
            (home / '.bash_history').write_text('existing command\n')
            payload = {'vm': commands[0]['vm'], 'commands': [c['name'] for c in commands],
                       'files': install_manual.guest_files(bundle, commands[0]['vm'], commands)}
            source = 'payload = ' + repr(payload) + '\n' + install_manual.GUEST_INSTALLER
            environment = dict(os.environ, HOME=str(home))
            for _ in range(2):
                subprocess.run([sys.executable, '-c', source], env=environment, check=True, stdout=subprocess.PIPE)
            self.assertTrue((home / '.bashrc').read_text().startswith('# existing configuration\n'))
            self.assertEqual((home / '.bashrc').read_text().count('# vmctl-netris-demo environment'), 1)
            self.assertEqual((home / '.profile').read_text().count('# vmctl-netris-demo environment'), 1)
            history = (home / '.bash_history').read_text()
            self.assertTrue(history.startswith('existing command\n'))
            self.assertEqual(history.count('host1-storage1-read\n'), 1)
            self.assertTrue(history.endswith('source ~/netris-demo/env.sh\n'))
            output = subprocess.check_output(['bash', '--noprofile', '--norc', '-c',
                'source "$HOME/netris-demo/env.sh"; source "$HOME/netris-demo/env.sh"; command -v host1-storage1-read; demo-help'],
                env=environment, text=True)
            self.assertIn(str(home / 'netris-demo/bin/host1-storage1-read'), output)
            self.assertIn('1. host1-storage1-mount', output)
            # Simulate login profile ordering and an existing shell's cached
            # resolution. Re-sourcing must promote, deduplicate, and uncache.
            output = subprocess.check_output(['bash', '--noprofile', '--norc', '-c',
                'set -e; source "$HOME/.profile"; '
                'test "$(command -v host1-storage1-read)" = "$HOME/netris-demo/bin/host1-storage1-read"; '
                'export PATH="$HOME/bin:$PATH"; '
                'hash -p "$HOME/bin/host1-storage1-read" host1-storage1-read; '
                'source "$HOME/netris-demo/env.sh"; source "$HOME/netris-demo/env.sh"; '
                'command -v host1-storage1-read; printf "%s\\n" "$PATH"'],
                env=environment, text=True)
            resolved, path = output.strip().splitlines()
            self.assertEqual(resolved, str(home / 'netris-demo/bin/host1-storage1-read'))
            self.assertEqual(path.split(':')[0], str(home / 'netris-demo/bin'))
            self.assertEqual(path.split(':').count(str(home / 'netris-demo/bin')), 1)


if __name__ == '__main__':
    unittest.main()
