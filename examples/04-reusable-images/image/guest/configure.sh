#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source /etc/vm/environment
source /usr/local/lib/tutorial/network.sh
static_address lan "$MAC1" "$ADDRESS1"
mkdir -p /srv/www
printf '%s: %s\n' "$(cat /opt/tutorial/label.txt)" "$MESSAGE" >/srv/www/index.html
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
