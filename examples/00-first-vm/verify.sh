#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
guest node python3 -c 'import os; assert os.listdir("/sys/class/net") == ["lo"]'
guest node uname -m
printf '00-first-vm: PASS\n'
