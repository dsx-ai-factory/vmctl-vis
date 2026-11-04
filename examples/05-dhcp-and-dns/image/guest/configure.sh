#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source /etc/vm/environment
source /usr/local/lib/tutorial/network.sh
if [[ $ROLE == services ]]; then
    static_address lan "$MAC1" "$ADDRESS1"
    interface=$(interface_for_mac "$MAC1")
    cat >/etc/dnsmasq.d/tutorial.conf <<EOF
interface=$interface
listen-address=10.105.0.2
bind-dynamic
no-resolv
domain=lab.test
local=/lab.test/
address=/web.lab.test/10.105.0.2
dhcp-range=10.105.0.100,10.105.0.150,255.255.255.0,1h
dhcp-option=option:router
dhcp-option=option:dns-server,10.105.0.2
dhcp-option=option:domain-search,lab.test
EOF
    dnsmasq --test
    systemctl enable --now dnsmasq
else
    dhcp_address lan "$MAC1"
fi
