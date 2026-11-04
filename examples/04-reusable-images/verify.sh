#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
wait_guest west curl --fail --silent --max-time 3 http://10.104.0.20:8080/ | grep -F 'Hello from the east office'
wait_guest east curl --fail --silent --max-time 3 http://10.104.0.10:8080/ | grep -F 'Hello from the west office'
printf '04-reusable-images: PASS\n'
