"""Scenario launcher forwards optional backend authentication."""
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import run


class LauncherTests(unittest.TestCase):
    def launch(self, *args):
        with patch('sys.argv', ['run.py', 'scenario.yaml', '--bin', '/tmp/vmctl-viz', *args]), \
                patch.object(run.subprocess, 'run') as process:
            process.return_value.returncode = 0
            self.assertEqual(run.main(), 0)
            return process.call_args.args[0]

    def test_token_file_is_optional(self):
        command = self.launch()
        self.assertNotIn('--backend-token', command)
        self.assertIn('--scenario-headless', command)

    def test_token_file_is_forwarded_when_supplied(self):
        with TemporaryDirectory() as temporary:
            token = Path(temporary) / 'backend.token'
            token.write_text('fixture-token\n')
            command = self.launch('--token-file', str(token))
        index = command.index('--backend-token')
        self.assertEqual(command[index + 1], 'fixture-token')


if __name__ == '__main__':
    unittest.main()
