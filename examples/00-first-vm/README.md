<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 00 — Your first VM

A single development machine with no Ethernet connection.

Prerequisites: [course setup](../README.md#prepare-the-host-and-images).
Budget: **1 vCPU, 512 MiB guest RAM**, plus host overhead;
shared 8-GiB virtual root image with per-VM writable layers. Build VMs use 1 GiB.

```text
`node` (no NICs) ⇄ vsock ⇄ host
```

## Learn

An **image** is a reusable disk template. A **VM** has its own writable root disk.
A **stack** declares and owns a group of resources. `version: "0.6"` is the
manifest format, not the installed vmctl release.

`nics: []` explicitly removes ordinary NICs. Omitting `nics` would request the
external `default` network. `allow_egress` defaults to false. SSH uses **vsock**,
a host/guest transport independent of Ethernet and IP. The image registers a
readiness probe; `wait_ready` waits for first-boot configuration to complete.

## Run

From the repository root, after preparing the shared image:

```sh
examples/00-first-vm/run.sh
just run examples/00-first-vm/vm.yaml
```

`run.sh` performs Up and verification. Viz Up can also start this manifest.

## Observe

```sh
vm stack config -f examples/00-first-vm/vm.yaml
vm shell tutorial-00-node -- ip address
vm logs tutorial-00-node
vm machine console tutorial-00-node
```

Only `lo` should appear in `ip address`. `uname -m` should report `x86_64`.
Open the VM terminal in viz: shell access still works. Console and logs provide
another diagnostic path; at the start of a console line, `~.` disconnects.

## Break and repair

Stop the stack, observe the stopped state, and start it again:

```sh
vm stack stop -f examples/00-first-vm/vm.yaml
vm stack up -f examples/00-first-vm/vm.yaml
```

A stopped VM retains its root disk. Stack Down deletes that disk. Neither
operation deletes the cached image. QEMU running and guest readiness are
separate observations; no health probe is registered yet.

## Verify and clean up

```sh
examples/00-first-vm/verify.sh
examples/00-first-vm/down.sh
```

Down deletes this lesson’s VMs and owned networks, and keeps cached images.

[Course index](../README.md) · [Next: 01](../01-first-lan/README.md)
