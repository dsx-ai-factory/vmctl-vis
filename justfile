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

# Open the editor (accepts a stack path and any editor flags).
run *args:
    cargo run --bin vmctl-viz -- "$@"

# Open the bundled synthetic example.
demo *args:
    cargo run --bin vmctl-viz -- examples/demo.yaml "$@"

# Open the large bundled NICo/DPF topology from the Netris branch.
netris *args:
    cargo run --bin vmctl-viz -- examples/nico-netris/nico-dpf.yaml "$@"

# Open the smaller NICo/Netris controller and switch example.
netris-controllers *args:
    cargo run --bin vmctl-viz -- examples/nico-netris/controllers.yaml "$@"

alias nico-dpf := netris
