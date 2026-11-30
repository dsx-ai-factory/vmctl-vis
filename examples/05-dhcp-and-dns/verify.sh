#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
guest client bash -c "ip -4 -o addr show | grep -E 'inet 10\.105\.0\.1[0-4][0-9]/24|inet 10\.105\.0\.150/24'"
wait_guest client getent ahostsv4 web.lab.test | grep -F '10.105.0.2'
guest client dig +short @10.105.0.2 web.lab.test | grep -Fx '10.105.0.2'
guest services sudo cat /var/lib/misc/dnsmasq.leases | grep -F '02:00:05:00:02:01'
guest client bash -c '[[ -z $(ip -4 route show default) ]]'
printf '05-dhcp-and-dns: PASS\n'
