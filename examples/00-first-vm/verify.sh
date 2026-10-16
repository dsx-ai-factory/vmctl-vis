#!/usr/bin/env bash
set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
guest node python3 -c 'import os; assert os.listdir("/sys/class/net") == ["lo"]'
guest node uname -m
printf '00-first-vm: PASS\n'
