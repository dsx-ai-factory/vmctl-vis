<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# Learn vmctl and networking

These numbered labs progress from one isolated VM to an office application with
routing, firewall rules, and persistent data. Each is independent: read in order,
but run only the lab you need. Every router, service, and application described
here has an implementation and an executable verifier.

## Course

| Lesson | Scenario | New concepts | VMs / guest RAM |
| --- | --- | --- | --- |
| [00 — First VM](00-first-vm/README.md) | Isolated development machine | Images, stacks, lifecycle, vsock, readiness, logs | 1 / 512 MiB |
| [01 — First LAN](01-first-lan/README.md) | Two office computers | Ethernet, MACs, IPv4/CIDR, ARP, ICMP | 2 / 1 GiB |
| [02 — First service](02-first-service/README.md) | Client and web server | TCP, listening ports, HTTP, service failures | 2 / 1 GiB |
| [03 — Host access](03-host-access/README.md) | Browser on the host | Egress NIC, loopback TCP publication | 1 / 512 MiB |
| [04 — Reusable images](04-reusable-images/README.md) | Two configured appliances | Parent layers, builds/cache, build arguments, first-boot environment | 2 / 1 GiB |
| [05 — DHCP and DNS](05-dhcp-and-dns/README.md) | Office addressing services | Broadcast, leases, DNS records and resolver configuration | 2 / 1 GiB |
| [06 — Routing](06-routing/README.md) | Office and server subnets | Gateways, forwarding, return routes, TTL | 3 / 1.5 GiB |
| [07 — Internet gateway](07-internet-gateway/README.md) | Shared outbound connection | NAT, conntrack, DNS forwarding | 2 / 1 GiB |
| [08 — Persistent data](08-persistent-data/README.md) | File server | Block volumes, filesystems, mounts, resource lifetime | 1 / 512 MiB |
| [09 — Office application](09-office-application/README.md) | Frontend, API, database | Dependencies, application readiness/health, firewall policy | 4 / 2 GiB |

Lessons **10–27 are planned, not implemented**. [ROADMAP.md](ROADMAP.md) records
their directory names, prerequisites, acceptance criteria, and feature coverage
so work can continue without reconstructing the original discussion.

## Prepare the host and images

The current manifests target **Linux amd64 with KVM**, a matching installed
vmctl client/daemon accepting stack format **0.6**, and working vsock. These are
explicit `arch: x86_64` / `accelerator: kvm` examples; no silent emulation fallback.
Use an installed `vm` in PATH. Python 3, Bash, and curl 7.71 or newer are required
on the host (curl's retry support handles HTTP services starting up).
The UI additionally needs the normal vmctl-vis build environment.

**QEMU 8 or newer and passt are required for the installed vmctl's managed
egress path**, used by 03, 07, and 08. `vm doctor` on some development versions
only checks that QEMU exists; an `ok` result does not establish this version
requirement. Configure the host through vmctl's documented host setup workflow.
The lessons do not change host networking or install host packages.

Run from the repository root:

```sh
vm version
vm doctor
examples/prepare.sh --bootstrap
examples/00-first-vm/run.sh
```

`--bootstrap` builds the Ubuntu 26.04 root from the checked-in
[`_shared/ubuntu`](_shared/ubuntu/Image.pkr.hcl) recipe, then derives the tutorial
tool image. It needs internet access for the Ubuntu cloud disk, its published
checksum, build plugin, and packages. The root recipe is adapted from vmctl's
Ubuntu library recipe; no neighboring checkout, registry credentials, or private
assets are needed. The published cloud image and apt packages can change;
record image hashes or export `.vmi` artifacts when a byte-identical baseline
is needed. This is not a promise of reproducible distribution package bytes.

If the selected catalog already contains the exact parent tag
`library/ubuntu-26.04-amd64:latest`, omit `--bootstrap`:

```sh
examples/prepare.sh
```

Tags are exact names. If your cached root is named
`library/ubuntu-26.04-amd64`, explicitly create the expected alias first:

```sh
vm image tag library/ubuntu-26.04-amd64 library/ubuntu-26.04-amd64:latest
```

The shared `tutorial/base:latest` image includes Python, curl, ping, traceroute,
tcpdump, DNS tools, dnsmasq, nftables, and filesystem tools. Installing these
tools does not configure DHCP, NAT, a firewall, or an application. Each lesson
shows the configuration that enables those behaviors. All image builds go
through `vm`; no direct Packer/QEMU invocation is required.

Budgets above are configured guest allocations, not measured host RSS. Each
guest has one vCPU and a shared 8-GiB virtual root image plus its writable layer.
Builders use 1 GiB; 08 and 09 each add a sparse 1-GiB volume. Allow additional
host memory and disk space for builds, downloaded images, and caches. See
[VALIDATION.md](VALIDATION.md) for actual verification and timings.

## Use the CLI and vis together

```sh
examples/01-first-lan/run.sh
just run examples/01-first-lan/vm.yaml
# Or use the browser:
just web examples/01-first-lan/vm.yaml
```

The UI joins the existing stack. Select a VM to open its terminal; start network
capture before generating traffic. `--demo` opens the 01 manifest for editing;
it does not deploy or configure a lab. Explicit file launch is the path for live
use, preserving the manifest's host location.

Every lesson has `vm.yaml`, `README.md`, `run.sh`, `verify.sh`, and `down.sh`.
`run.sh` keeps the lab available for exploration. If it fails, inspect the output
and clean up with that lesson's `down.sh`. In 01–03, it explicitly runs the
adjacent `configure.sh` after Up; direct vis Up needs that step too. From 04 on,
each lesson's image and first-boot script perform its guest setup, so UI Up is
sufficient once the shared parent exists.

The scripts, vis, and manual commands all use vmctl's normal configuration and
default catalog. No tutorial state directory is needed. Stack, VM, and owned network
names use `tutorial-NN` prefixes; host ports 28083 and 28088 must be available.
No YAML field makes a guest configure an IP address automatically: inspect the
guest scripts alongside the declared NIC intent.

## Verification and cleanup

Static validation needs `vm`, Bash, and Python; it creates no VMs:

```sh
python3 examples/check.py
```

Live checks require the prepared base image and host prerequisites:

```sh
python3 examples/check.py --live
python3 examples/check.py --live 00 01 02
```

The runner refuses existing selected tutorial stack names, validates manifests,
builds/starts each lesson, verifies it, tests cold stop/start, and tears it down
even on failure. For 08 and 09 it also writes a marker, destroys and recreates
the stack without deleting volumes, then checks retention. Logs go to
`artifacts/tutorial-check/`. Cached images remain. The internet check in 07
additionally depends on external DNS/HTTPS reachability.

Interactive cleanup is per lesson:

```sh
examples/01-first-lan/down.sh
examples/08-persistent-data/down.sh             # keeps documents
examples/08-persistent-data/down.sh --volumes   # deletes documents too
```

The interactive `down.sh` first stops guests gracefully so pending writes can
flush; the check runner force-cleans failed test resources. Retention is not a
guarantee of application consistency after abrupt power loss.

Stop retains VM disks and networks. Stack Down removes VM root disks and owned
networks but retains named volumes; `--volumes` removes those explicitly. Guest
health checks are observations, not automatic repair.

## Replacing the former examples

The former launcher, x86 fabric, and controller integration examples have been removed.
Synthetic documents needed for layout/export regression tests now live under
[`tests/fixtures`](../tests/fixtures/README.md). They are not runnable labs.

Deleting a manifest does not stop an existing deployment. If you previously
started `launcher-toy` or `x86-fabric`, select its original catalog and inspect
`vm stack list`. When ready, remove it by its recorded name, for example
`vm --state-dir /original/catalog stack down x86-fabric --force`. Add `--volumes`
only if its retained data is disposable. The tutorial migration does not remove
existing user deployments.
