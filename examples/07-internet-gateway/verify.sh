#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
guest client ping -c 2 -W 2 10.107.0.1
wait_guest client getent ahostsv4 example.com
# This acceptance check deliberately needs external HTTPS access.
guest client curl --fail --silent --show-error --connect-timeout 5 --max-time 20 "${TUTORIAL_INTERNET_URL:-https://example.com/}" >/dev/null
guest gateway sudo nft list chain ip tutorial postrouting | grep -E 'packets [1-9][0-9]*.*masquerade'
printf '07-internet-gateway: PASS\n'
