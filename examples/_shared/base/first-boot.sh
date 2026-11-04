#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source /etc/vm/environment
# Keep the root image's runtime SSH identity contract.
/usr/local/libexec/vm-library-authorize-key
if [[ -x /opt/tutorial/configure.sh ]]; then
    /opt/tutorial/configure.sh
fi
mkdir -p /var/lib/tutorial
touch /var/lib/tutorial/configured
