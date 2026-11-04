#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
vm health "$STACK-database" "$STACK-app" "$STACK-frontend"
guest client python3 - <<'GUEST'
import json
from urllib.request import urlopen

def get():
    with urlopen('http://10.109.0.20:8080/', timeout=5) as response:
        return json.load(response)
a, b = get(), get()
assert b['visits'] > a['visits'], (a, b)
assert b['frontend'] == b['app'] == 'ok', b
print(b)
GUEST
# Prove the route exists before attributing denial to the firewall.
guest client ping -c 2 -W 2 10.109.1.10
if guest client curl --fail --silent --max-time 3 http://10.109.1.10:8080/; then
    echo 'Unexpected direct database access from the client' >&2; exit 1
fi
if guest client curl --fail --silent --max-time 3 http://10.109.0.30:8080/; then
    echo 'Unexpected direct API access from the client' >&2; exit 1
fi
guest database sudo nft list chain inet tutorial input | grep -E 'packets [1-9][0-9]*.*reject'
printf '09-office-application: PASS\n'
