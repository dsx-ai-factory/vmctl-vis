#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
# Pass --volumes explicitly to delete persistent tutorial data.
vm stack stop -f "$LAB_DIR/vm.yaml"
vm stack down "$STACK" --force "$@"
