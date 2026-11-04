#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source /etc/vm/environment
source /usr/local/lib/tutorial/network.sh
static_address first "$MAC1" "$ADDRESS1" "${GATEWAY:-}"
if [[ $ROLE == client ]]; then exit 0; fi
if [[ $ROLE == app ]]; then
    static_address second "$MAC2" "$ADDRESS2"
    echo 'net.ipv4.ip_forward=1' >/etc/sysctl.d/90-tutorial-router.conf
    sysctl -p /etc/sysctl.d/90-tutorial-router.conf
fi
if [[ $ROLE == database ]]; then
    source /usr/local/lib/tutorial/volume.sh
    mount_data
fi
if [[ $ROLE == database || $ROLE == app ]]; then
    allowed=10.109.1.1
    [[ $ROLE != app ]] || allowed=10.109.0.20
    cat >/etc/nftables.conf <<EOF
flush ruleset
table inet tutorial {
  chain input {
    type filter hook input priority 0; policy accept;
    iifname "lo" accept
    ct state established,related accept
    ip saddr $allowed tcp dport 8080 counter accept
    tcp dport 8080 counter reject with tcp reset
  }
}
EOF
    systemctl enable --now nftables
fi
cat >/etc/systemd/system/tutorial-app.service <<UNIT
[Unit]
Description=Tutorial $ROLE
After=network.target
RequiresMountsFor=/srv/data
[Service]
Environment=ROLE=$ROLE
ExecStart=/usr/bin/python3 /opt/tutorial/server.py
Restart=on-failure
[Install]
WantedBy=multi-user.target
UNIT
systemctl daemon-reload
systemctl enable --now tutorial-app.service
# A dependency is ready only when its complete application path responds.
for ((attempt=0; attempt<30; attempt++)); do
    if curl --fail --silent --max-time 2 http://127.0.0.1:8080/healthz; then exit 0; fi
    sleep 1
done
exit 1
