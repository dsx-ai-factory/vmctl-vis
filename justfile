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

# Start the host backend (accepts a stack path and backend flags, e.g. --dist dist).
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

# Build and serve the optimized browser app and backend (accepts a stack path and backend flags).
web *args:
    python3 scripts/run_web.py "$@"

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
    cargo check --locked -p vmctl-viz-web --target wasm32-unknown-unknown
