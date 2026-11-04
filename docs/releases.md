<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# CI and releases

The current public release scope is **source only**. Follow
[source release preparation](source-release.md) for the OSRB/security handoff.
Tags do not publish binaries. The packaging jobs below remain available for
internal validation and a separately approved future binary distribution.

Pull requests and pushes to `main` run formatting, workflow lint, Python tests,
example validation, Clippy with warnings denied, and Rust tests on Linux x64,
Windows x64, and Apple Silicon. Linux x64 builds optimized executables for the
desktop scenario and frame-rate checks; Windows and Apple Silicon build debug
executables. The browser release build and headless Chromium tests run alongside
the native jobs. Browser tests cover file
imports, YAML/JSON/diagram downloads, invalid input, unsaved changes, undo/redo,
and large topologies.

The manual release build enables all six native platforms and optimized executables. A separate
packaging stage combines the native artifacts with the single browser build,
extracts each ZIP, and smoke-tests its executables, browser launcher, and static
assets on the matching OS and CPU. ZIP artifacts remain available for seven days.
To exercise this entire process without publishing, run **Actions → CI → Run
workflow** with **Build and smoke-test all six release ZIPs** checked.

## Build speed and caches

Rust caches include downloaded crates and compiled dependency artifacts, keyed
by platform, Rust toolchain, Cargo manifests/lockfile, and compiler settings.
Unused runner toolchains are removed before computing the cache key, so unrelated
preinstalled Rust updates do not invalidate it. Ordinary commits reuse those dependencies; Cargo rebuilds changed application
code. Dependencies are saved even when a later test fails. Normal checks and
optimized release builds use separate cache keys. Trunk is a checksum-verified
prebuilt binary, and its downloaded tools are cached. The browser assets are built
once and passed to the six packaging jobs as a workflow artifact. Required artifact
uploads retry once after ten seconds if GitHub's artifact service fails; a second
failure fails the job. The retry reuses the files already built on that runner.

GitHub allows pull requests and tags to restore caches from `main`, but a cache
created inside a pull request is only reusable by that pull request; tag caches
are likewise scoped to that tag. Main builds warm the normal-check caches. Run
CI manually on `main` with release ZIPs enabled to warm all six optimized caches
before releasing, especially after changing Rust or dependencies. Caches can be
evicted, so every job also works with an empty cache. See GitHub's
[cache access restrictions](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching#restrictions-for-accessing-a-cache).

## Supported release targets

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

## Binary publication (separate approval)

Binary publication is disabled unless the repository variable
`BINARY_RELEASE_APPROVED` is exactly `true`. Enable it only after approval covers
all six native ZIPs, browser assets, dependency notices, and signing policy.
Configure required reviewers on the `public-release` environment first; adding
the environment name to a workflow does not configure its protection settings.

1. Update `[workspace.package].version` in `Cargo.toml` and refresh `Cargo.lock`
   with `cargo check --workspace`. Commit and merge the version change.
2. Tag that commit using the exact version prefixed with `v`:

   ```sh
   git tag -a v0.1.0 -m "vmctl-viz 0.1.0"
   git push origin v0.1.0
   ```

After separate approval, manually dispatch **Binary release (separate approval)**
on the version tag. The workflow checks the tag against the workspace version, runs the
entire CI and Security workflows on the tagged commit, and waits for every check and all six
ZIPs. It creates a draft GitHub Release, uploads the ZIPs and `SHA256SUMS`, then
publishes it with generated release notes. A version such as `0.2.0-rc.1` produces
a prerelease. A failed upload leaves a draft that a rerun can finish; already
published releases are not overwritten. Do not move a published tag.

Creating or pushing a tag alone does not start publication. No personal access
token is needed. Only the publish job receives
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
`dist` tree, browser launcher, installation instructions, `LICENSE`, `NOTICE`,
`THIRD_PARTY_NOTICE`, and the `LICENSES` directory. ZIPs preserve Unix
executable permissions. Each release asset is named
`vmctl-viz-v<version>-<os>-<architecture>.zip`.
