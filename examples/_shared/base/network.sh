#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

# Called explicitly by lessons. No networking is configured merely by sourcing it.
set -euo pipefail
interface_for_mac() {
    local path
    for path in /sys/class/net/*; do
        if [[ $(cat "$path/address") == "$1" ]]; then
            basename "$path"
            return
        fi
    done
    printf 'No interface with MAC %s\n' "$1" >&2
    return 1
}
static_address() {
    local label=$1 mac=$2 cidr=$3 gateway=${4:-}
    local interface
    interface=$(interface_for_mac "$mac")
    mkdir -p /etc/systemd/network
    cat >"/etc/systemd/network/00-tutorial-$label.network" <<EOF
[Match]
MACAddress=$mac
[Network]
Address=$cidr
DHCP=no
IPv6AcceptRA=no
LinkLocalAddressing=no
EOF
    if [[ -n $gateway ]]; then
        printf 'Gateway=%s\n' "$gateway" >>"/etc/systemd/network/00-tutorial-$label.network"
    fi
    networkctl reload
    networkctl reconfigure "$interface"
    for ((attempt=0; attempt<30; attempt++)); do
        if ip -4 -o address show dev "$interface" | grep -Fq " $cidr "; then return; fi
        sleep 1
    done
    echo "Address $cidr did not appear on $interface" >&2
    return 1
}
dhcp_address() {
    local label=$1 mac=$2 interface
    interface=$(interface_for_mac "$mac")
    mkdir -p /etc/systemd/network
    cat >"/etc/systemd/network/00-tutorial-$label.network" <<EOF
[Match]
MACAddress=$mac
[Network]
DHCP=ipv4
IPv6AcceptRA=no
LinkLocalAddressing=no
[DHCPv4]
UseDNS=yes
UseDomains=yes
EOF
    networkctl reload
    networkctl reconfigure "$interface"
    for ((attempt=0; attempt<45; attempt++)); do
        if ip -4 -o address show dev "$interface" scope global | grep -q 'inet '; then return; fi
        sleep 1
    done
    echo "No DHCP address on $interface" >&2
    return 1
}
