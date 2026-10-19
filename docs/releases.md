# CI and releases

GitHub Actions runs formatting, workflow lint, Python tests, example validation,
Clippy with warnings denied, Rust tests, and optimized native/browser builds on
pushes to `main` and pull requests. The six native jobs run on the corresponding OS and
CPU, including ARM64. Each job extracts and smoke-tests its release ZIP, including
the browser launcher and its static assets, before uploading it as a CI artifact.
The browser job also exercises file imports, YAML/JSON/diagram downloads, invalid
input, unsaved changes, undo/redo, and large topologies in headless Chromium.
Artifacts remain available for seven days. CI can also be started manually.

| ZIP suffix | Runner | Rust target |
| --- | --- | --- |
| `linux-x64` | Ubuntu 22.04 | `x86_64-unknown-linux-gnu` |
| `linux-arm64` | Ubuntu 22.04 ARM | `aarch64-unknown-linux-gnu` |
| `macos-x64` | macOS 15 Intel | `x86_64-apple-darwin` |
| `macos-arm64` | macOS 14 Apple Silicon | `aarch64-apple-darwin` |
| `windows-x64` | Windows 2022 | `x86_64-pc-windows-msvc` |
| `windows-arm64` | Windows 11 ARM | `aarch64-pc-windows-msvc` |

Linux builds target glibc 2.35+. macOS builds set a macOS 11 deployment target.
Windows builds link the Visual C++ runtime statically. ARM means 64-bit ARM.
The Python supervisor tests and shutdown integration checks run on Linux; Unix
shell/PTY fixtures run on Linux and macOS. Platform-independent Rust tests run
on all six platforms. The ignored live-vmctl integration test remains opt-in.
The ignored navigation profiling benchmark also remains opt-in.
Hardware-backed VM operations are not exercised by hosted CI.
Example YAML is checked against the app's Rust schema and topology model. The
additional `python3 examples/check.py` validation needs vmctl and is a local check.

## Publish a release

1. Update `[workspace.package].version` in `Cargo.toml` and refresh `Cargo.lock`
   with `cargo check --workspace`. Commit and merge the version change.
2. Tag that commit using the exact version prefixed with `v`:

   ```sh
   git tag -a v0.1.0 -m "vmctl-viz 0.1.0"
   git push origin v0.1.0
   ```

The Release workflow checks the tag against the workspace version, runs the
entire CI workflow on the tagged commit, and waits for every check and all six
ZIPs. It creates a draft GitHub Release, uploads the ZIPs and `SHA256SUMS`, then
publishes it with generated release notes. A version such as `0.2.0-rc.1` produces
a prerelease. A failed upload leaves a draft that a rerun can finish; already
published releases are not overwritten. Do not move a published tag.

No personal access token is needed. Only the publish job receives
`contents: write` through the built-in `GITHUB_TOKEN`; build jobs have read access.
The repository/organization must allow Actions, the pinned actions used here,
GitHub-hosted runners, and release creation. These runner labels are available for
[public and private repositories](https://docs.github.com/en/actions/reference/runners/github-hosted-runners).
Branch protection and signing credentials are separate repository settings.

The macOS bundle is ad-hoc signed, not Developer ID signed or notarized. Windows
executables are unsigned. Publishing trusted signed builds would require Apple
and Windows signing credentials. The ZIP's installation guide documents opening
these builds and the required platform libraries. vmctl itself is installed
separately.

## Reproduce locally

The Rust toolchain is pinned in `rust-toolchain.toml`. CI uses the same toolchain,
the checked-in lockfile, and Trunk 0.21.14. After installing the Linux development
libraries listed in the workflow, run:

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features -- --test-threads=1
python3 -m unittest discover -s scripts -p 'test_*.py'
python3 -m compileall -q scripts examples
just web-setup
cargo clippy --locked -p vmctl-viz-web --target wasm32-unknown-unknown --all-features -- -D warnings
trunk build --release
cargo build --locked --release -p vmctl-viz-cli -p vmctl-viz-server
python3 scripts/package_release.py build --platform linux-x64 --binaries target/release
python3 scripts/smoke_release.py artifacts/release/*.zip
```

Packaging scripts need Python 3.11+; end users do not. Use the matching platform
name and native machine when packaging macOS or Windows. Packages contain one
top-level folder, the desktop executable (an `.app` on macOS), server, complete
`dist` tree, browser launcher, and installation instructions. ZIPs preserve Unix
executable permissions. Each release asset is named
`vmctl-viz-v<version>-<os>-<architecture>.zip`.
