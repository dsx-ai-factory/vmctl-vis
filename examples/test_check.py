# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Ownership and failure regression checks for the live tutorial runner."""
import io
import json
import subprocess
import unittest
from unittest.mock import patch

from check import cleanup_stack


class CleanupTests(unittest.TestCase):
    def test_successful_down_does_not_touch_individual_machines(self):
        with patch("check.subprocess.run", return_value=subprocess.CompletedProcess([], 0)) as run, patch("check.subprocess.check_output") as inventory:
            cleanup_stack(["vm"], {}, "tutorial-03", io.StringIO())
        inventory.assert_not_called()
        self.assertEqual(run.call_count, 1)
        self.assertEqual(run.call_args.args[0], ["vm", "stack", "down", "tutorial-03", "--force", "--volumes"])

    def test_failed_pending_start_is_cancelled_only_for_exact_owner(self):
        machines = {"machines": [
            {"id": "ours", "name": "tutorial-03-web", "stack": "tutorial-03"},
            {"id": "unowned", "name": "tutorial-03-looking-name"},
            {"id": "other", "name": "tutorial-030-web", "stack": "tutorial-030"},
        ]}
        results = [subprocess.CompletedProcess([], status) for status in (1, 0, 0)]
        with patch("check.subprocess.run", side_effect=results) as run, patch("check.subprocess.check_output", return_value=json.dumps(machines)):
            cleanup_stack(["vm"], {}, "tutorial-03", io.StringIO())
        commands = [call.args[0] for call in run.call_args_list]
        self.assertEqual(commands[1], ["vm", "kill", "ours"])
        self.assertEqual(commands[0], commands[2])
        self.assertEqual(len(commands), 3)

    def test_cleanup_failure_remains_an_error(self):
        results = [subprocess.CompletedProcess([], 1), subprocess.CalledProcessError(1, ["vm", "stack", "down"])]
        with patch("check.subprocess.run", side_effect=results), patch("check.subprocess.check_output", return_value='{"machines": []}'):
            with self.assertRaises(subprocess.CalledProcessError):
                cleanup_stack(["vm"], {}, "tutorial-03", io.StringIO())


if __name__ == "__main__":
    unittest.main()
