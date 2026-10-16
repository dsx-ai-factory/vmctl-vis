#!/usr/bin/env bash
set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
require_port 28083
up
"$LAB_DIR/configure.sh"
"$LAB_DIR/verify.sh"
