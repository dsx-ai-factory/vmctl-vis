<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# Source release scope and Apple-related dependency evidence

This OSRB request covers the source repositories NVIDIA/vmctl,
NVIDIA/vmctl-library, NVIDIA/vmctl-examples, and NVIDIA/vmctl-vis. It excludes
NVIDIA distribution of executables, containers, VM images, generated ROMs, and
built QEMU. Build recipes and source patches are included; customers fetch and
build their own third-party dependencies. A later binary or image distribution
needs its own assessment of the artifacts and applicable terms.

## Material included in the visualizer repository

The source release includes Cargo manifests/lockfile, dependency metadata,
license and attribution evidence under `compliance/`, and the repository's
implementation and explicitly attributed inherited/copied assets. It includes
upstream objc2 license/provenance documents under `license-supplements/`, not
the objc2/dispatch implementation sources, generated SDK bindings, or an Apple
SDK. The Cargo configuration has target rustflags and no vendored-source
replacement. The tracked-file inventory contains no dispatch/objc2 crate source
trees or crate archives. This statement concerns source archives/repository
contents, not the output of a later customer build.

## dispatch 0.2.0

[The exact locked package record](dependencies.json) identifies
`pkg:cargo/dispatch@0.2.0`, archive SHA-256
`bd0c93bb4b0c6d9b77f4435b0ae98c24d17f1c45b2ff844c6151a07256ca923b`, and Cargo VCS
revision `82d6c7a5b75dc0c71c3f46f87bb6c16a476f7748` in
[SSheldon/rust-dispatch](https://github.com/SSheldon/rust-dispatch/tree/82d6c7a5b75dc0c71c3f46f87bb6c16a476f7748).
Its [published manifest](https://docs.rs/crate/dispatch/0.2.0/source/Cargo.toml)
declares MIT and author Steven Sheldon. The published archive has no license or
copyright notice file; the pinned upstream notice gap is recorded in
[dependency-review.json](dependency-review.json). A generic MIT reference is
not represented as an upstream-specific copyright notice.

The implementation is solely customer-fetched from crates.io in this request.
The dependency graph records `objc2-foundation@0.2.2 -> dispatch@0.2.0` in the
all-target inventory. Do not interpret an all-target graph as proof that a
particular Linux, Windows, Apple, or browser build includes that code. OSRB is
asked to assess the missing notice in this source-only/customer-build scope.

## objc2, block2, dispatch2 and framework crates

The [exact package inventory](dependencies.json) records package versions,
crate checksums, source revisions, license declarations, notice paths and
dependency edges. It includes both legacy objc2 0.5.3 / block2 0.5.1 and newer
objc2 0.6.5 / block2 0.6.2, plus dispatch2 0.3.1, objc2-encode 4.1.0 and the
locked framework crates; evidence is not limited to one version family.

Pinned upstream [LICENSE.md](license-supplements/madsmtm--objc2/7b1abfd750a2cacaea71d6a56ecfb83cb7de560b/LICENSE.md)
states that objc2, block2, objc2-foundation and objc2-encode are MIT, with other
crates offered under Zlib, Apache-2.0 or MIT at the user's option. It also states
that the crates derive from Apple SDKs and records uncertainty concerning
distribution of SDK-derived works. The [supplement inventory](README.md) links
all retained revision-specific declarations, including older LICENSE.txt
notices. Permissive SPDX declarations do not resolve that SDK provenance issue.

The implementation and generated bindings are solely customer-fetched for this
source-only request. NVIDIA includes the linked license/provenance evidence,
but does not include Apple SDKs, Xcode, SDK binaries or the affected crate
implementation sources. OSRB should assess the OSS compliance implications in
this defined scope. Any unresolved interpretation of Apple SDK/Xcode contractual
terms belongs with the BU attorney. Recording these questions does not itself
establish an approval blocker or an approval.
