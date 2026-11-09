#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

import unittest

from web_csp import apply_policy


class PolicyBuildTests(unittest.TestCase):
    def test_hashes_inline_scripts_but_not_external_scripts(self):
        page = '<meta content="__VMCTL_SCRIPT_HASHES__"><script>hello</script><script src="app.js"></script>'
        output = apply_policy(page)
        self.assertIn("'sha256-LPJNul+wow4m6DsqxbninhsWHlwfp0JecwQzYpOLmCQ='", output)
        self.assertEqual(output.count("sha256-"), 1)

    def test_live_reload_settings_are_outside_the_hashed_script(self):
        page = ("<head><meta content=\"__VMCTL_SCRIPT_HASHES__\"></head><script>"
                "let address='{{__TRUNK_ADDRESS__}}';let base='{{__TRUNK_WS_BASE__}}';</script>")
        output = apply_policy(page)
        self.assertIn("address=window.location.host", output)
        self.assertIn("base=document.querySelector('meta[name=trunk-ws-base]').content", output)
        self.assertIn('content="{{__TRUNK_WS_BASE__}}"', output)

    def test_missing_placeholder_fails_closed(self):
        with self.assertRaises(ValueError):
            apply_policy("<script>hello</script>")


if __name__ == "__main__":
    unittest.main()
