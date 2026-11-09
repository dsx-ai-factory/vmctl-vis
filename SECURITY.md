<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# Security

## Reporting a vulnerability

Report suspected vulnerabilities through [NVIDIA Product Security](https://www.nvidia.com/en-us/security/report-vulnerability/).
Include the affected revision, reproduction steps, platform, and impact. Do not
put credentials, private manifests, packet captures, or exploitable details in a
public issue. No supported stable release or security response SLA is declared
by this prerelease project.

## Local backend trust model

The backend can read and write stack manifests, invoke `vm`, deploy or remove VMs,
open guest terminals, and capture traffic. It runs with the launching user's
permissions. Use trusted manifests, vmctl executables, plugins, and scenario
files. Scenario files can contain commands that intentionally execute in guests,
invoke host tools through stack operations, and write recording artifacts on the
host. They are operational input, not sandboxed documents.

The standalone backend binds only to loopback. Browser requests must use a
loopback Host and either the matching HTTP origin or an explicitly trusted
origin. The development UI origins on localhost/127.0.0.1 port 8080 are trusted
by default. Do not serve untrusted applications on those origins. Host/Origin
checks reject browser DNS rebinding and cross-origin access; they do not
authenticate native processes running on the same host.

Use `--require-token` on shared hosts and keep the generated connection URL
private. Tokens are optional by default for the local workflow. `--allow-origin`
grants the named browser origin full backend access; only configure origins you
control. For remote access, use an authenticated SSH tunnel to a loopback listener.
Do not expose this service through a public reverse proxy or port forward.

The packaged browser UI sets a Content Security Policy that allows scripts from
its own origin and the build's explicitly hashed inline scripts. It blocks other
inline scripts and JavaScript evaluation while allowing WebAssembly compilation.
Serve the UI only from an origin you control; scripts already hosted on that
origin and browser extensions are outside this policy's protection.

The app has no multi-user authorization, role separation, or tenant isolation.
The intended boundary is one trusted user controlling their own vmctl host. Packet
captures, terminal output, manifests, screenshots, scenario recordings, and saved
browser state may contain sensitive information. Review these before sharing.

## Release checks

The Security workflow checks the locked dependency graph against RustSec,
compares generated dependency/notice evidence, and scans Git history for secrets.
The ordinary CI workflow runs formatting, Clippy, tests, and browser/native checks.
These checks supplement project-specific security review; they do not establish
OSRB approval or NVIDIA security signoff. See [source release preparation](docs/source-release.md).
