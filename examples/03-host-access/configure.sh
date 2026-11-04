#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
guest web sudo bash -s <<'GUEST'
set -euo pipefail
mkdir -p /srv/www
printf 'Hello through a published TCP port\n' >/srv/www/index.html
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
