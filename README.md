<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# vmctl-viz

A desktop and browser UI for vmctl stacks. Edit stack YAML, manage VMs, and explore
network topology and live traffic in an interactive graph.

![vmctl-viz showing a stack topology with VMs, devices, and network connections](docs/images/topology.png)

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
If the backend requires a token, append the launcher's `#token=…` fragment.

[Examples](examples/README.md) · [Architecture](docs/architecture.md) · [CI and releases](docs/releases.md)

## Recorded desktop scenarios

Run YAML-driven demos and behavior checks with terminal scripts, traffic capture,
screenshots, and MP4 recording:

```bash
cargo run --release -- --scenario examples/scenarios/editor.yaml
```

[Scenario configuration and commands](docs/scenarios.md). Video recording requires FFmpeg.

## License and security

First-party code is licensed under [MIT](LICENSE). Existing file notices and the
exceptions in [NOTICE](NOTICE) take precedence. Dependency licenses and bundled
font notices are recorded in [THIRD_PARTY_NOTICE](THIRD_PARTY_NOTICE).

See [SECURITY.md](SECURITY.md) for the local-backend trust model and vulnerability
reporting, and [source release preparation](docs/source-release.md) for review
inputs and release gates.

### Included license material

Inherited files under `examples/_shared/base/`, `examples/_shared/ubuntu/` and
`tests/fixtures/` retain Apache-2.0 as individually listed in [NOTICE](NOTICE),
with the full text in [LICENSES/Apache-2.0.txt](LICENSES/Apache-2.0.txt).

The following subdirectories preserve upstream license material for dependency
review. They do not contain vendored dependency implementations. Same-license
copies are retained to preserve distinct upstream notices and pinned provenance.

| Subdirectory | License text |
| --- | --- |
| `compliance/license-supplements/AccessKit--accesskit/a55d3e1a18bb9ef0e4bccc9083fb13c3e0ad8969` | [Apache-2.0: LICENSE-APACHE](compliance/license-supplements/AccessKit--accesskit/a55d3e1a18bb9ef0e4bccc9083fb13c3e0ad8969/LICENSE-APACHE) · [MIT: LICENSE-MIT](compliance/license-supplements/AccessKit--accesskit/a55d3e1a18bb9ef0e4bccc9083fb13c3e0ad8969/LICENSE-MIT) |
| `compliance/license-supplements/DoumanAsh--clipboard-win/ed27008ae5d1f10cfbb266de039f0fb35fd05a56` | [BSL-1.0: LICENSE](compliance/license-supplements/DoumanAsh--clipboard-win/ed27008ae5d1f10cfbb266de039f0fb35fd05a56/LICENSE) |
| `compliance/license-supplements/aclysma--profiling/8271551172eb6fa4cba47369aedd93790c623df9` | [Apache-2.0: LICENSE-APACHE](compliance/license-supplements/aclysma--profiling/8271551172eb6fa4cba47369aedd93790c623df9/LICENSE-APACHE) · [MIT: LICENSE-MIT](compliance/license-supplements/aclysma--profiling/8271551172eb6fa4cba47369aedd93790c623df9/LICENSE-MIT) |
| `compliance/license-supplements/emilk--egui/49682f8baa058bf49e011035cfbd6e825f88a5ef` | [Apache-2.0: LICENSE-APACHE](compliance/license-supplements/emilk--egui/49682f8baa058bf49e011035cfbd6e825f88a5ef/LICENSE-APACHE) · [MIT: LICENSE-MIT](compliance/license-supplements/emilk--egui/49682f8baa058bf49e011035cfbd6e825f88a5ef/LICENSE-MIT) |
| `compliance/license-supplements/emilk--ehttp/19098b23dcef57d8f29bee7faf6703b53f465047` | [Apache-2.0: LICENSE-APACHE](compliance/license-supplements/emilk--ehttp/19098b23dcef57d8f29bee7faf6703b53f465047/LICENSE-APACHE) · [MIT: LICENSE-MIT](compliance/license-supplements/emilk--ehttp/19098b23dcef57d8f29bee7faf6703b53f465047/LICENSE-MIT) |
| `compliance/license-supplements/gfx-rs--rspirv/8afc3d0ac8e158128cd1410bb2e4b4c26ab11bb4` | [Apache-2.0: LICENSE](compliance/license-supplements/gfx-rs--rspirv/8afc3d0ac8e158128cd1410bb2e4b4c26ab11bb4/LICENSE) |
| `compliance/license-supplements/jni-rs--jni-rs/33045a124105c939d1e2cbdcb5a39e5d868ffa03` | [Apache-2.0: LICENSE-APACHE](compliance/license-supplements/jni-rs--jni-rs/33045a124105c939d1e2cbdcb5a39e5d868ffa03/LICENSE-APACHE) · [MIT: LICENSE-MIT](compliance/license-supplements/jni-rs--jni-rs/33045a124105c939d1e2cbdcb5a39e5d868ffa03/LICENSE-MIT) |
| `compliance/license-supplements/jni-rs--jni-rs/5ae9458a4ec44c5318f37ddc7569c1d4ae8a69e7` | [Apache-2.0: LICENSE-APACHE](compliance/license-supplements/jni-rs--jni-rs/5ae9458a4ec44c5318f37ddc7569c1d4ae8a69e7/LICENSE-APACHE) · [MIT: LICENSE-MIT](compliance/license-supplements/jni-rs--jni-rs/5ae9458a4ec44c5318f37ddc7569c1d4ae8a69e7/LICENSE-MIT) |
| `compliance/license-supplements/jni-rs--jni-sys/64d77b7a5f119d7b55b4e2c169a4668067ff59e6` | [Apache-2.0: LICENSE-APACHE](compliance/license-supplements/jni-rs--jni-sys/64d77b7a5f119d7b55b4e2c169a4668067ff59e6/LICENSE-APACHE) · [MIT: LICENSE-MIT](compliance/license-supplements/jni-rs--jni-sys/64d77b7a5f119d7b55b4e2c169a4668067ff59e6/LICENSE-MIT) |
| `compliance/license-supplements/madsmtm--objc2/4fc083f1c6d6784577e38b0ee8dbd344481e2fd2` | [MIT: LICENSE.txt](compliance/license-supplements/madsmtm--objc2/4fc083f1c6d6784577e38b0ee8dbd344481e2fd2/LICENSE.txt) |
| `compliance/license-supplements/madsmtm--objc2/5237cbf081d04ef75a1f6a207b4018e7c1ae7438` | [MIT: LICENSE.txt](compliance/license-supplements/madsmtm--objc2/5237cbf081d04ef75a1f6a207b4018e7c1ae7438/LICENSE.txt) |
| `compliance/license-supplements/madsmtm--objc2/7b1abfd750a2cacaea71d6a56ecfb83cb7de560b` | [MIT / Apache-2.0 / Zlib (see upstream scope): LICENSE.md](compliance/license-supplements/madsmtm--objc2/7b1abfd750a2cacaea71d6a56ecfb83cb7de560b/LICENSE.md) |
| `compliance/license-supplements/madsmtm--objc2/8852b424193ca41602281b3d7540d7c8ed51e49a` | [MIT / Apache-2.0 / Zlib (see upstream scope): LICENSE.md](compliance/license-supplements/madsmtm--objc2/8852b424193ca41602281b3d7540d7c8ed51e49a/LICENSE.md) |
| `compliance/license-supplements/madsmtm--objc2/8d214f5477365ffcbcbb7de058c86ed9a518efb7` | [MIT / Apache-2.0 / Zlib (see upstream scope): LICENSE.md](compliance/license-supplements/madsmtm--objc2/8d214f5477365ffcbcbb7de058c86ed9a518efb7/LICENSE.md) |
| `compliance/license-supplements/madsmtm--objc2/b4167b582b2f75f9a1be75495c41b765344fd03c` | [MIT / Apache-2.0 / Zlib (see upstream scope): LICENSE.md](compliance/license-supplements/madsmtm--objc2/b4167b582b2f75f9a1be75495c41b765344fd03c/LICENSE.md) |
| `compliance/license-supplements/madsmtm--objc2/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df` | [MIT / Apache-2.0 / Zlib (see upstream scope): LICENSE.md](compliance/license-supplements/madsmtm--objc2/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df/LICENSE.md) |
| `compliance/license-supplements/madsmtm--objc2/e282618be4c3a3b9542957e0c8540e9588472ce8` | [MIT: LICENSE.txt](compliance/license-supplements/madsmtm--objc2/e282618be4c3a3b9542957e0c8540e9588472ce8/LICENSE.txt) |
| `compliance/license-supplements/retep998--winapi-rs/796a8e6c2971dc2ff1bcff166e6671284f9b5b6b` | [Apache-2.0: LICENSE-APACHE](compliance/license-supplements/retep998--winapi-rs/796a8e6c2971dc2ff1bcff166e6671284f9b5b6b/LICENSE-APACHE) · [MIT: LICENSE-MIT](compliance/license-supplements/retep998--winapi-rs/796a8e6c2971dc2ff1bcff166e6671284f9b5b6b/LICENSE-MIT) |
| `compliance/license-supplements/rust-mobile--ndk/10f2ba388fca20f7349996ebae26ccda7a6fda5c` | [Apache-2.0: LICENSE-APACHE](compliance/license-supplements/rust-mobile--ndk/10f2ba388fca20f7349996ebae26ccda7a6fda5c/LICENSE-APACHE) · [MIT: LICENSE-MIT](compliance/license-supplements/rust-mobile--ndk/10f2ba388fca20f7349996ebae26ccda7a6fda5c/LICENSE-MIT) |
| `compliance/license-supplements/rust-mobile--ndk/49bbbba16c58ff63cb8a0ad0eca5a9fb7ecaec25` | [Apache-2.0: LICENSE-APACHE](compliance/license-supplements/rust-mobile--ndk/49bbbba16c58ff63cb8a0ad0eca5a9fb7ecaec25/LICENSE-APACHE) · [MIT: LICENSE-MIT](compliance/license-supplements/rust-mobile--ndk/49bbbba16c58ff63cb8a0ad0eca5a9fb7ecaec25/LICENSE-MIT) |
| `compliance/license-supplements/rust-windowing--gl-rs/ea503e8d5fb6d73c6030e6191ce738cd3bf3433e` | [Apache-2.0: LICENSE](compliance/license-supplements/rust-windowing--gl-rs/ea503e8d5fb6d73c6030e6191ce738cd3bf3433e/LICENSE) |
| `compliance/license-supplements/rust-windowing--gl-rs/f150967b1c44ae888e6676f93f639ebc82771bdc` | [Apache-2.0: LICENSE](compliance/license-supplements/rust-windowing--gl-rs/f150967b1c44ae888e6676f93f639ebc82771bdc/LICENSE) |
| `compliance/license-supplements/tokio-rs--valuable/9efc29b6e58cef28f6566a47aa7e142a55fead77` | [MIT: LICENSE](compliance/license-supplements/tokio-rs--valuable/9efc29b6e58cef28f6566a47aa7e142a55fead77/LICENSE) |

Standard license references under `compliance/license-reference-texts/` are
identified by SPDX license name and exact text path in
[license-reference-texts.json](compliance/license-reference-texts.json). They
are evidence copies, not a second project license grant. The Gruvbox MIT
reference and attribution are under
[compliance/manual-assets/gruvbox/ef8864bb42bf244f0295d1c5a403b27e3d139695/](compliance/manual-assets/gruvbox/ef8864bb42bf244f0295d1c5a403b27e3d139695/),
including [MIT-license-reference.txt](compliance/manual-assets/gruvbox/ef8864bb42bf244f0295d1c5a403b27e3d139695/MIT-license-reference.txt).

External contributions are currently closed; see [CONTRIBUTING.md](CONTRIBUTING.md).
