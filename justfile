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

# Open the large bundled NICo/DPF topology from the fabric branch.
fabric *args:
    cargo run --bin vmctl-viz -- examples/nico-fabric/nico-dpf.yaml "$@"

# Open the smaller NICo/fabric controller and switch example.
fabric-controllers *args:
    cargo run --bin vmctl-viz -- examples/nico-fabric/controllers.yaml "$@"

alias nico-dpf := fabric
