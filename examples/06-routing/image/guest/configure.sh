#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source /etc/vm/environment
source /usr/local/lib/tutorial/network.sh
static_address first "$MAC1" "$ADDRESS1" "${GATEWAY:-}"
if [[ $ROLE == router ]]; then
    static_address second "$MAC2" "$ADDRESS2"
    echo 'net.ipv4.ip_forward=1' >/etc/sysctl.d/90-tutorial-router.conf
    sysctl -p /etc/sysctl.d/90-tutorial-router.conf
fi
