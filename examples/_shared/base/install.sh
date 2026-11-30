#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
cloud-init status --wait
apt-get update
apt-get install -y --no-install-recommends python3 curl iproute2 iputils-ping \
    traceroute tcpdump dnsutils dnsmasq nftables e2fsprogs util-linux
systemctl disable --now dnsmasq nftables
install -d /usr/local/lib/tutorial /usr/local/libexec
install -m 0644 /tmp/tutorial-network.sh /usr/local/lib/tutorial/network.sh
install -m 0644 /tmp/tutorial-volume.sh /usr/local/lib/tutorial/volume.sh
install -m 0755 /tmp/tutorial-authorize-key.sh /usr/local/libexec/vm-library-authorize-key
install -m 0755 /tmp/tutorial-first-boot.sh /usr/local/libexec/vm-first-boot
rm -f /var/lib/tutorial/configured
cloud-init clean --logs
rm -f /var/lib/dbus/machine-id
truncate -s 0 /etc/machine-id
