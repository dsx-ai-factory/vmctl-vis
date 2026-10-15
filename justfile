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
    cargo run --release --bin vmctl-viz -- "$@"

# Open an unoptimized build for debugging.
run-dev *args:
    cargo run --bin vmctl-viz -- "$@"

# Start the host backend (optionally --stack /path/to/vm.yaml --dist dist).
backend *args:
    cargo run -p vmctl-viz-server -- "$@"

# Open just the editor; the launcher remains available from Stacks.
editor *args:
    cargo run --release --bin vmctl-viz -- --editor "$@"

# Open the bundled synthetic example.
demo *args:
    cargo run --release --bin vmctl-viz -- examples/demo.yaml "$@"

# Open the large bundled NICo/DPF topology from the Netris branch.
netris *args:
    cargo run --release --bin vmctl-viz -- examples/nico-netris/nico-dpf.yaml "$@"

# Open the smaller NICo/Netris controller and switch example.
netris-controllers *args:
    cargo run --release --bin vmctl-viz -- examples/nico-netris/controllers.yaml "$@"

alias nico-dpf := netris

# Install the browser target and current Trunk packaging tool.
web-setup:
    rustup target add wasm32-unknown-unknown
    cargo install --locked trunk --version 0.21.14

# Serve an optimized browser editor with automatic rebuilds.
web *args:
    NO_COLOR=true trunk serve --release "$@"

# Serve an unoptimized browser build with WebGL debug checks.
web-dev *args:
    NO_COLOR=true trunk serve "$@"

# Package a static website in dist/ (accepts --public-url /your/subpath/).
web-build *args:
    NO_COLOR=true trunk build --release "$@"

# Check the browser target without packaging it.
web-check:
    cargo check --locked -p vmctl-viz-web --target wasm32-unknown-unknown
