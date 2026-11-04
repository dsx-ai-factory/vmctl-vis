# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Checks and profilers accept both server authentication modes."""
import unittest

from backend_connection import auth_headers, browser_url, parse_launcher


class BackendConnectionTests(unittest.TestCase):
    def test_default_launcher_connects_without_authorization(self):
        origin, token = parse_launcher("http://127.0.0.1:43219/")
        self.assertEqual(origin, "http://127.0.0.1:43219")
        self.assertEqual(auth_headers(token), {})
        self.assertEqual(browser_url(origin, token, editor=True),
                         "http://127.0.0.1:43219/?editor")

    def test_token_is_decoded_for_header_and_encoded_for_browser(self):
        origin, token = parse_launcher("http://[::1]:43219/#token=fixture%2Bvalue%26extra")
        self.assertEqual(auth_headers(token), {"Authorization": "Bearer fixture+value&extra"})
        self.assertEqual(browser_url(origin, token, editor=True),
                         "http://[::1]:43219/?editor#token=fixture%2Bvalue%26extra")


if __name__ == "__main__":
    unittest.main()
