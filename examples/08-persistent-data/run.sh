#!/usr/bin/env bash
set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
vm stack build -f "$LAB_DIR/vm.yaml"
require_port 28088
up
"$LAB_DIR/verify.sh"
