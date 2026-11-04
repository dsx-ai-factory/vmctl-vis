#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

# Shared host plumbing only; lesson behavior lives beside each manifest.
set -euo pipefail
LAB_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[1]}")" && pwd)
LAB_NUMBER=${LAB_DIR##*/}
LAB_NUMBER=${LAB_NUMBER%%-*}
STACK="tutorial-$LAB_NUMBER"
guest() { vm shell "$STACK-$1" -- "${@:2}"; }
require_port() {
    python3 - "$1" "$STACK" <<'PY'
import json
import socket
import subprocess
import sys
port = int(sys.argv[1])
inventory = json.loads(subprocess.check_output(["vm", "ps", "--format", "json"], text=True))
for machine in inventory["machines"]:
    if machine.get("stack") == sys.argv[2] and machine["state"] in ("running", "frozen"):
        if any(publication["host_port"] == port for publication in machine.get("publications", [])):
            sys.exit(0)  # Rerunning this lesson may reuse its own live publication.
try:
    with socket.socket() as listener:
        listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        listener.bind(("127.0.0.1", port))
except OSError as error:
    raise SystemExit(f"Host port {port} is unavailable: {error}. Choose a free port in vm.yaml, run.sh, and verify.sh before starting this lab.")
PY
}
wait_guest() {
    local machine=$1
    shift
    for ((attempt=0; attempt<30; attempt++)); do
        if guest "$machine" "$@"; then return 0; fi
        sleep 1
    done
    printf 'Timed out checking %s\n' "$machine" >&2
    return 1
}
up() {
    vm stack validate -f "$LAB_DIR/vm.yaml"
    vm stack up -f "$LAB_DIR/vm.yaml"
}
