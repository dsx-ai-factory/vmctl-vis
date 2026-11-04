#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source /etc/vm/environment
source /usr/local/lib/tutorial/network.sh
static_address lan "$MAC1" "$ADDRESS1" "${GATEWAY:-}"
if [[ $ROLE == client ]]; then
    interface=$(interface_for_mac "$MAC1")
    cat >>/etc/systemd/network/00-tutorial-lan.network <<'DNS'
DNS=10.107.0.1
Domains=~.
DNS
    networkctl reload
    networkctl reconfigure "$interface"
    exit 0
fi
lan=$(interface_for_mac "$MAC1")
uplink=''
resolver=''
for ((attempt=0; attempt<60; attempt++)); do
    uplink=$(ip -4 route show default | awk 'NR==1 {print $5}')
    if [[ -n $uplink && $uplink != "$lan" ]]; then
        resolver=$(resolvectl dns "$uplink" | sed 's/^[^:]*: *//' | awk '{print $1}')
        [[ -n $resolver ]] && break
    fi
    sleep 1
done
[[ -n $uplink && $uplink != "$lan" && -n $resolver ]]
echo 'net.ipv4.ip_forward=1' >/etc/sysctl.d/90-tutorial-router.conf
sysctl -p /etc/sysctl.d/90-tutorial-router.conf
cat >/etc/nftables.conf <<EOF
flush ruleset
table ip tutorial {
  chain forward {
    type filter hook forward priority 0; policy drop;
    ct state established,related counter accept
    iifname "$lan" oifname "$uplink" counter accept
  }
  chain postrouting {
    type nat hook postrouting priority 100; policy accept;
    ip saddr 10.107.0.0/24 oifname "$uplink" counter masquerade
  }
}
EOF
systemctl enable --now nftables
cat >/etc/dnsmasq.d/tutorial.conf <<EOF
interface=$lan
listen-address=10.107.0.1
bind-dynamic
no-resolv
server=$resolver
EOF
dnsmasq --test
systemctl enable --now dnsmasq
