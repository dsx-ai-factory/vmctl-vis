#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
guest alice sudo bash -s <<'GUEST'
source /usr/local/lib/tutorial/network.sh
static_address lan 02:00:01:00:01:01 10.101.0.10/24
GUEST
guest bob sudo bash -s <<'GUEST'
source /usr/local/lib/tutorial/network.sh
static_address lan 02:00:01:00:02:01 10.101.0.20/24
GUEST
