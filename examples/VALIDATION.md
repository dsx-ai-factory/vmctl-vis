<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# Tutorial validation

Validation date: **2026-10-16**. These results cover the implemented 00–09
curriculum; the lessons in [ROADMAP.md](ROADMAP.md) are still planned.

**All ten lessons passed live acceptance on QEMU 11.1.2**, including cold
restarts and the two named-volume retention checks.

## Tested environment

- Linux amd64, Ubuntu 22.04.5 host, KVM and vhost-vsock available.
- Matching installed vmctl client/daemon: `1.0.0-dev`, revision
  `47a041716d78b789e4e39f6824a3ce5ddf7e3c87`, state schema 50, stack format 0.6.
- QEMU **11.1.2**, with the daemon configured to select that installation;
  passt `2026_01_20.386b5f5` for managed egress.
- Ubuntu 26.04 amd64 guests, 1 vCPU / 512 MiB each; image builders use 1 GiB.
- Dedicated disposable catalogs, separate from existing user deployments.

The installed vmctl's egress implementation requires QEMU **8.0 or newer**.
That is a minimum, not a pin to QEMU 8. Its host doctor did not reject the old
host QEMU 6.2, but starting an egress guest did. The ordinary-VM lessons here
do not require a particular QEMU minor release. Native devices are a separate
compatibility path: the sibling vmctl checkout pins its custom frontend to
QEMU 10.2.4; stock QEMU 11.1.2 does not supply that frontend. Recheck the target
vmctl release when implementing lesson 21.

## Live acceptance

Every completed row includes initial start, the lesson's executable verifier,
cold stop/start and repeated verification, and removal of test resources.
Elapsed times include cleanup and lesson image builds where a cache miss occurs;
they exclude shared root/base preparation and are observations, not targets.

| Lesson | Result | Elapsed | Assertions beyond VM inventory |
| --- | --- | --- | --- |
| 00 | Pass | 36.4 s | vsock shell with only loopback, guest architecture |
| 01 | Pass | 74.9 s | Bidirectional ping and ARP neighbor MAC |
| 02 | Pass | 71.4 s | HTTP response from the separate client VM |
| 03 | Pass | 38.9 s | HTTP through host loopback publication |
| 04 | Pass | 92.7 s | Derived image, distinct per-VM messages, cache reuse |
| 05 | Pass | 92.3 s | DHCP lease, DNS answer, no unintended default route |
| 06 | Pass | 129.9 s | Bidirectional routed traffic and expected traceroute hop |
| 07 | Pass | 110.8 s | Client DNS and external HTTPS, gateway NAT counter |
| 08 | Pass | 82.8 s | ext4 mount, published HTTP, retained marker after VM destruction/recreation |
| 09 | Pass | 238.7 s | Full HTTP chain, increasing SQLite counter, health, routed ping, rejected direct API/database HTTP, retained marker |

00, 01, 02, 04, 05, and 06 also passed an earlier run using the host's original
QEMU 6.2. Final qualification uses QEMU 11.1.2.

The clean bootstrap path was tested in an initially empty catalog. Those
historical checks used disposable catalogs; the current scripts use vmctl's
defaults. To prepare and check the tutorial now:

```sh
examples/prepare.sh --bootstrap
python3 examples/check.py --live 00 01 02 04 05 06
```

The root recipe downloaded the public Ubuntu cloud image and verified its
published checksum; the base recipe installed the tutorial tools. Lessons 00
and 04 then passed against that newly built baseline, covering both direct boot
and a derived image. The root/base output identities for that run were:

- `library/ubuntu-26.04-amd64:latest`: `b897d03cb48f…`
- `tutorial/base:latest`: `12efd66b17d3…`

The other egress/storage checks used a separately prepared tutorial base derived
from an existing Ubuntu library image. The checked-in recipes do not promise
byte-identical Ubuntu downloads or apt package contents over time.

## Repository checks

- All 10 manifests accepted by the installed `vm stack validate`; all tutorial
  Bash/Python scripts passed syntax validation.
- Three runner cleanup regressions passed, including exact stack ownership and
  failure propagation: `python3 -m unittest discover -s examples -p 'test_*.py'`.
- `cargo test --workspace --locked`: 159 tests passed, 2 ignored.
- The normally ignored `real_vmctl_accepts_export_and_normalized_semantics_match`
  test passed explicitly against the installed vmctl and the new demo manifest.
- Formatting, strict Clippy, and Wasm compilation passed.
- The packaged browser smoke test passed with Playwright's cached Chromium:
  file picker, drag/drop, YAML/JSON/SVG/PNG/Mermaid downloads, invalid import,
  unsaved changes, and the large topology fixture. Snap Chromium returned an
  empty download in this environment; the non-Snap browser completed all checks.

Local logs are under `artifacts/tutorial-check/`,
`artifacts/tutorial-bootstrap-check/`, and `artifacts/tutorial-*.log`; browser
screenshots/downloads are under `artifacts/web-check/`. These generated files
are ignored by Git. This document records the portable acceptance evidence.

## Compatibility findings and limits

- Host publications require free ports. The wrappers check availability before
  starting 03 and 08; their defaults are 28083 and 28088. Change the matching
  values in the manifest, run script, and verifier if needed.
- The tested vmctl build gives a data volume and an egress NIC the same PCI slot
  when a guest has no managed NICs. Lesson 08 uses a normal office-LAN attachment
  as well as egress and storage; that topology passed. This is a vmctl allocation
  limitation, not a reason to downgrade QEMU.
- HTTP verification allows bounded startup retries. Guest management readiness
  can precede a separately started HTTP listener or egress DHCP configuration.
- Retention checks flush writes and stop guests gracefully before destroying VM
  root disks. They do not establish crash consistency or storage replication.
- A failed pending start can be retried by this vmctl build before a later
  catalog operation. The runner cancels only machines owned by its exact stack
  before retrying cleanup. A failed passt bind also exposed an empty PID-file
  recovery issue; port preflight prevents that known trigger in these wrappers.
- All test VMs, owned networks, volumes, image catalogs, and build outputs were
  removed. Catalog removal left a temporary database/lock remnant after
  unregistering; its resource tables were confirmed empty before removing it.
  Existing user deployments were retained.
- These runs cover Linux amd64/KVM. ARM64, TCG, nested KVM, native devices,
  alternate vmctl releases, and every interactive fault exercise were not
  qualified. Lesson 07 additionally depends on external DNS/HTTPS availability.
