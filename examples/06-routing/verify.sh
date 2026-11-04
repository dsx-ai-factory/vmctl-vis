#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
guest client ping -c 2 -W 2 10.106.2.20
guest server ping -c 2 -W 2 10.106.1.10
guest router sysctl -n net.ipv4.ip_forward | grep -Fx 1
guest client traceroute -n -I -m 3 -w 2 10.106.2.20 | grep -F '10.106.1.1'
printf '06-routing: PASS\n'
