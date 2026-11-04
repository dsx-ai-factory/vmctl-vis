# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

set positional-arguments := true

# List available commands.
default:
    @just --list

# Build the workspace (accepts Cargo flags, e.g. just build --release).
build *args:
    cargo build --workspace "$@"

# Remove Cargo build outputs.
clean:
    cargo clean

# Open the optimized app (accepts a stack path and any editor flags).
run *args:
    cargo run --release --bin vmctl-vis -- "$@"

# Open an unoptimized build for debugging.
run-dev *args:
    cargo run --bin vmctl-vis -- "$@"

# Start the host backend (accepts a stack path and backend flags, e.g. --dist dist).
backend *args:
    cargo run -p vmctl-vis-server -- "$@"

# Open the editor (alias for run).
editor *args:
    cargo run --release --bin vmctl-vis -- "$@"

# Generate traffic across a running stack (stack path, --pps, etc.).
traffic *args:
    uv run scripts/traffic_show.py "$@"

# Validate the tutorial, or pass --live to exercise it with vmctl's defaults.
examples-check *args:
    python3 examples/check.py "$@"

# Install the browser target and current Trunk packaging tool.
web-setup:
    rustup target add wasm32-unknown-unknown
    cargo install --locked trunk --version 0.21.14

# Build and serve the optimized browser app and backend (accepts a stack path and backend flags).
web *args:
    python3 scripts/run_web.py "$@"

# Build, serve, and open the app in Chrome with Vulkan (accepts a stack path and backend flags).
web-vulkan *args:
    python3 scripts/run_web.py --vulkan "$@"

# Run the backend and rebuilding browser UI (accepts a stack path and backend flags).
web-dev *args:
    python3 scripts/run_web.py --dev "$@"

# Serve only the optimized frontend; connect to an independently run backend.
web-ui *args:
    NO_COLOR=true trunk serve --release "$@"

# Serve only the unoptimized frontend (accepts Trunk flags).
web-ui-dev *args:
    NO_COLOR=true trunk serve "$@"

# Package a static website in dist/ (accepts --public-url /your/subpath/).
web-build *args:
    NO_COLOR=true trunk build --release "$@"

# Check the browser target without packaging it.
web-check:
    cargo check --locked -p vmctl-vis-web --target wasm32-unknown-unknown
