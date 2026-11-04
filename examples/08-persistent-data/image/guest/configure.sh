#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source /etc/vm/environment
source /usr/local/lib/tutorial/network.sh
source /usr/local/lib/tutorial/volume.sh
static_address lan "$MAC1" "$ADDRESS1"
mount_data
if [[ ! -f /srv/data/index.html ]]; then
    printf 'This file lives on a named volume\n' >/srv/data/index.html
fi
cat >/etc/systemd/system/tutorial-web.service <<'UNIT'
[Unit]
Description=Tutorial HTTP server
After=network.target
[Service]
ExecStart=/usr/bin/python3 -m http.server 8080 --bind 0.0.0.0 --directory /srv/data
Restart=on-failure
[Install]
WantedBy=multi-user.target
UNIT
systemctl daemon-reload
systemctl enable --now tutorial-web.service
