<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

> **Alpha release — APIs may change.**

# vmctl-vis

A desktop and browser UI for vmctl stacks. Edit stack YAML, manage VMs, and explore
network topology and live traffic in an interactive graph.

![vmctl-vis showing a stack topology with VMs, devices, and network connections](docs/images/topology.png)

## Getting started

Build from source using the instructions below. The current public release scope
is source code; prebuilt executables are a separate distribution.

## Build from source

Requires Rust 1.95+. For live controls, install vmctl with `vm` on your `PATH`.

```bash
git clone https://github.com/NVIDIA-dev/vmctl-vis.git
cd vmctl-vis
cargo run --release -- --demo

# Open your own stack
cargo run --release -- /path/to/vm.yaml
```

For the browser, install `just` and Python 3, then run:

```bash
just web-setup
just web /path/to/vm.yaml
```

Open the **Launcher** URL printed in the terminal.
Connection tokens are off by default. Use `just web --require-token` to require one.

Selecting **File → Open live stack** adds `?stack=<stack-id>` to the browser URL.
Bookmark or copy this URL to reopen that config after connecting to its backend.
Refreshing the page restores the selected stack and the backend connection saved
for that browser tab, including settings entered in the connection dialog.
If the backend requires a token, append the launcher's `#token=…` fragment.

[Examples](examples/README.md) · [Architecture](docs/architecture.md) · [CI and releases](docs/releases.md)

Network capture has no network or attachment count cap. Each active attachment
currently uses a capture worker, so actual capacity depends on host resources.
Recent flow and VNI history remain bounded; these buffers do not restrict which
networks or attachments can capture.

## Recorded desktop scenarios

Run YAML-driven demos and behavior checks with terminal scripts, traffic capture,
screenshots, and MP4 recording:

```bash
cargo run --release -- --scenario examples/scenarios/editor.yaml
```

[Scenario configuration and commands](docs/scenarios.md). Video recording requires FFmpeg.

## License and security

[MIT](LICENSE). See [NOTICE](NOTICE) for file-specific exceptions and
[THIRD_PARTY_NOTICE](THIRD_PARTY_NOTICE) for dependency licenses.
The retained [Apache-2.0 license text](LICENSES/Apache-2.0.txt) covers the
file-specific Apache exceptions. The [supplementary license inventory](compliance/README.md)
links the collected upstream notices and provenance evidence.

[Security policy](SECURITY.md) · [Contribution policy](CONTRIBUTING.md)
