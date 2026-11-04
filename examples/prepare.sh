#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/_shared/host.sh"
cd -- "$LAB_DIR"
if [[ ${1:-} == --bootstrap ]]; then
    vm image build -t library/ubuntu-26.04-amd64:latest "$LAB_DIR/_shared/ubuntu"
elif [[ $# != 0 ]]; then
    echo 'Usage: examples/prepare.sh [--bootstrap]' >&2
    exit 2
fi
vm image build -t tutorial/base:latest "$LAB_DIR/_shared/base"
