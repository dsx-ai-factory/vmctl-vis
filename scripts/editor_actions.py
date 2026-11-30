# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Shared explicit editor actions for browser checks."""


def open_selected_terminal(page):
    modifier = "Meta" if page.evaluate("navigator.platform.includes('Mac')") else "Control"
    page.keyboard.press(f"{modifier}+Enter")
    page.wait_for_timeout(250)
