#!/usr/bin/env bash
set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
# Pass --volumes explicitly to delete persistent tutorial data.
vm stack stop -f "$LAB_DIR/vm.yaml"
vm stack down "$STACK" --force "$@"
