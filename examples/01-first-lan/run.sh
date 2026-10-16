#!/usr/bin/env bash
set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
up
"$LAB_DIR/configure.sh"
"$LAB_DIR/verify.sh"
