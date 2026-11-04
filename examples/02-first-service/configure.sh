#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
guest client sudo bash -s <<'GUEST'
source /usr/local/lib/tutorial/network.sh
static_address lan 02:00:02:00:01:01 10.102.0.10/24
GUEST
guest web sudo bash -s <<'GUEST'
source /usr/local/lib/tutorial/network.sh
static_address lan 02:00:02:00:02:01 10.102.0.20/24
mkdir -p /srv/www
printf 'Hello from the office web server\n' >/srv/www/index.html
cat >/etc/systemd/system/tutorial-web.service <<'UNIT'
[Unit]
Description=Tutorial HTTP server
After=network.target
[Service]
ExecStart=/usr/bin/python3 -m http.server 8080 --bind 0.0.0.0 --directory /srv/www
Restart=on-failure
[Install]
WantedBy=multi-user.target
UNIT
systemctl daemon-reload
systemctl enable --now tutorial-web.service
GUEST
