#!/usr/bin/env bash
set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
guest alice ping -c 2 -W 2 10.101.0.20
guest bob ping -c 2 -W 2 10.101.0.10
guest alice ip neigh show 10.101.0.20 | grep -F '02:00:01:00:02:01'
printf '01-first-lan: PASS\n'
