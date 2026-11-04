<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# Public source release preparation

This release covers the vmctl-vis source tree and build instructions under MIT,
with the file-specific exceptions in [NOTICE](../NOTICE). It does not authorize
publishing executables, browser Wasm bundles, containers, VM images, or an
externally hosted service. Cargo dependencies are downloaded by the recipient;
they are not vendored into the source tree.

The repository is prepared for review. The files here are evidence, not an OSRB
approval or security signoff. Keep internal ticket IDs, reviewer discussions,
credentials, and raw scan findings in the internal review system rather than
adding them to the public source tree.

## Review package

| Evidence | Purpose |
| --- | --- |
| `LICENSE`, `NOTICE`, `LICENSES/`, `REUSE.toml` | MIT grant, preserved Apache files, file-specific licensing and attribution |
| `Cargo.lock` | Exact dependency versions and registry integrity checksums |
| `compliance/dependencies.csv` | Dante-compatible ten-column OSRB inventory |
| `compliance/dependencies.json` | All-target/all-feature graph, scopes, source URLs, license declarations and notice hashes |
| `THIRD_PARTY_NOTICE` | Collected upstream license, copyright and bundled-font texts |
| `compliance/license-supplements.json` | Pinned upstream texts omitted from crate archives |
| `compliance/license-reference-texts.json` | Pinned standard license references; these do not substitute for missing author notices |
| `compliance/dependency-review.json` | Unresolved dependency license and provenance questions |
| `compliance/manual-assets.json`, `.csv` | Manually inventoried copied palette and its provenance |
| `SECURITY.md`, `docs/architecture.md` | Trust boundaries, supported deployment and reporting route |
| CI and Security workflow results | Tests, Clippy, advisory scan, notice freshness and history secret scan |

The generated inventory deliberately includes optional, platform-specific,
build-time, and test dependencies. It is a conservative source-build inventory,
not proof that every package is linked into every target. No alternative in an
`OR` license expression is selected automatically. An internal repository field
marked pending must be completed by the submitting owner.

## Regenerate and validate

Use the pinned Rust toolchain and Python 3.11+:

```sh
cargo fetch --locked
python3 scripts/dependency_inventory.py
python3 scripts/dependency_inventory.py --check
python3 scripts/dependency_inventory.py --check --strict
cargo install --locked cargo-audit --version 0.22.2
cargo audit
go install github.com/zricethezav/gitleaks/v8@v8.30.1
gitleaks git --redact --log-opts=--all .
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features -- --test-threads=1
python3 -m unittest discover -s scripts -p 'test_*.py'
python3 -m unittest discover -s examples/scenarios/fabric -p 'test_*.py'
python3 -m unittest discover -s examples/scenarios/fabric-demo -p 'test_*.py'
python3 -m unittest discover -s examples/reference/dsx-gb300 -p 'test_*.py'
```

`--check` verifies that generated evidence matches the lockfile, metadata, and
pinned notice sources. `--strict` additionally fails for a package with no
collected upstream license text. It currently reports `dispatch@0.2.0`; retain
that finding as dependency due diligence for recipients building from source.
The crate is not vendored or shipped in this source release, so it does not block
the source repository notice control. Reassess its notice before shipping binaries. A successful freshness check does not resolve a license question.
Pinned supplement records must be updated when their crate versions change.

The security workflow refreshes the advisory database each run. Its exit code
blocks known vulnerabilities; maintenance warnings still need an explicit
review disposition. Never suppress an advisory just to make CI pass.
Use the [complete CI workflow](releases.md) for browser and target-platform
validation. Hardware-backed VM workflows need the approved vmctl host workflow
and cleanup; ordinary unit tests do not validate real virtualization.

## Manual scope beyond Cargo

| Component | Source-release relationship | Review action |
| --- | --- | --- |
| Rust 1.95.0, Trunk 0.21.14 and its downloaded tools | Build tools installed by the developer | Record tool versions and download sources; no tool binaries are shipped |
| Python, Playwright/Chromium, actionlint, Gitleaks, cargo-audit and GitHub Actions | Test and review infrastructure | Review pinned workflow versions and keep scanner/database versions with results |
| vmctl and its plugins | Separately installed external runtime | Confirm public availability, supported interface and its independent release approval |
| Ubuntu images and apt-installed packages in examples | Downloaded/built when a user runs examples | Review recipes and third-party sources; built VM images are outside this release |
| FFmpeg and Linux graphics/capture tools | Optional external runtime tools | Keep external installation and redistribution scope explicit |
| fabric/NICO integrations | Repository-authored source implementing documented API workflows | Keep external workflow references and independently installed service requirements clear |
| DSX/GB300 reference models and screenshots | Generated source/data and recorded images | Review cited public documents and local model provenance; inspect images for private data |
| Gruvbox palette | Copied/adapted source values | Preserve upstream MIT declaration, author attribution and complete MIT terms in the manual inventory |

Embedded fonts are included in the Cargo inventory and notice collection. Review
Ubuntu-font-1.0/OFL terms and exported font outlines if binary or generated-asset
distribution is added later. Other compound expressions and Apple SDK-derived
bindings are listed in the dependency review file.

## Approval and publication gates

1. Confirm the product owner, proposed public repository, release version,
   intended audience, MIT terms, and exact source scope in a project-specific
   OSRB request. Dante's review records do not cover this project.
2. Preserve the licensing and attribution material in `NOTICE` and the compliance
   inventories. Distinguish material included in the source tree from dependencies
   downloaded by recipients; a downstream dependency review item does not itself
   establish a source-repository notice failure.
3. Register or locate the project's security review. Attach the architecture,
   trust model, changes and regression evidence, dependency and secret scan
   results. Confirm the required organizational SAST/compliance services and
   acceptance criteria with the security owner. Local scanners are supplemental.
4. Decide whether publication means a clean source snapshot or the entire Git
   repository. Removed lab addresses and resource identifiers remain in older
   commits. A secret scanner does not detect all confidential information. Review
   every ref/history range that will become public; do not rewrite history without
   explicit authorization. Also inspect screenshots and reference datasets.
5. Commit the reviewed tree, run all required checks on that exact revision,
   attach the full commit SHA and source archive SHA-256 to both reviews, and
   obtain their approvals. Any subsequent code or dependency change requires
   refreshed evidence and the reviewers' disposition.
6. Have an authorized maintainer publish only the approved source scope after
   confirming repository access controls and reporting ownership. Keep approval
   records and evidence retention in the internal review system.

For a clean source snapshot, `git archive` can export the approved commit without
Git history. Inspect the archive member list and scan the extracted content
before computing its final digest. Do not include ignored `target/`, `dist/`,
`artifacts/`, downloaded tools, credentials, local manifests, captures or recordings.
GitHub's automatic source archives contain the complete tagged tree; review that
complete tree before tagging it publicly.

The binary workflow is manual, gated by `BINARY_RELEASE_APPROVED`, and uses a
`public-release` environment. Leave the variable unset for source-only approval.
Environment protection and required branch checks must be configured by a
repository administrator; workflow files cannot establish those settings.
