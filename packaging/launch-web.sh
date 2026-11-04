#!/bin/sh
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set -eu
package_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
exec "$package_dir/vmctl-viz-server" --dist "$package_dir/dist" "$@"
