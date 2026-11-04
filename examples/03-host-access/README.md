<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 03 — Reach a guest from the host

A developer opens a guest application in a host browser.

Prerequisites: [course setup](../README.md#prepare-the-host-and-images).
Budget: **1 vCPU, 512 MiB guest RAM**, plus host overhead;
shared 8-GiB virtual root image with per-VM writable layers. Build VMs use 1 GiB.

```text
host 127.0.0.1:28083 → egress forwarding → web :8080
```

## Learn

`publish` exposes one **TCP port** on host loopback. It requires `allow_egress:
true`, which adds a separate host-mediated egress NIC. There is no managed LAN
in this lesson. Publication does not make a managed LAN directly reachable
from the host, and `127.0.0.1` on the host is different from guest loopback.

The service binds to all guest IPv4 interfaces so it accepts forwarded traffic.
Only the local host can access this publication directly. Port 28083 must be free.

## Run

From the repository root, after preparing the shared image:

```sh
examples/03-host-access/run.sh
just run examples/03-host-access/vm.yaml
```

`run.sh` performs Up, then the explicit guest setup in `configure.sh`, then verification. If you use viz Up directly, run `configure.sh` once afterward.

## Observe

```sh
curl -v http://127.0.0.1:28083/
vm publish list tutorial-03-web
vm shell tutorial-03-web -- ip -4 route
```

Open [the published page](http://127.0.0.1:28083/) in a browser and expect
`Hello through a published TCP port`. The viz network capture observes managed
network bridges; it does not claim coverage of this separate egress path.

## Break and repair

Inside the guest, stop `tutorial-web`. The host curl should fail. Start the
service again and rerun `verify.sh`. Then stop/start the stack: the listener
vanishes while stopped and returns on start because publication intent persists.

## Verify and clean up

```sh
examples/03-host-access/verify.sh
examples/03-host-access/down.sh
```

Down deletes this lesson’s VMs and owned networks, and keeps cached images.

[Previous: 02](../02-first-service/README.md) · [Course index](../README.md) · [Next: 04](../04-reusable-images/README.md)
