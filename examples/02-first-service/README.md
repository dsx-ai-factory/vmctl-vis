<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 02 — Your first service

A workstation requests a page from an office web server.

Prerequisites: [course setup](../README.md#prepare-the-host-and-images).
Budget: **2 vCPUs, 1024 MiB guest RAM**, plus host overhead;
shared 8-GiB virtual root image with per-VM writable layers. Build VMs use 1 GiB.

```text
client 10.102.0.10 ── LAN ── web 10.102.0.20:8080
```

## Learn

Ethernet and IP provide reachability; **TCP** connects a client socket to a
listening server port. **HTTP** carries the request and response on that connection.
The client chooses an ephemeral source port; the server listens on TCP 8080.

[`configure.sh`](configure.sh) sets the two addresses, writes a page, and installs
a systemd unit running Python's standard-library HTTP server. `0.0.0.0` means
listen on all IPv4 interfaces; it is not an address clients should connect to.
The page and unit belong to this VM's root disk.

## Run

From the repository root, after preparing the shared image:

```sh
examples/02-first-service/run.sh
just run examples/02-first-service/vm.yaml
```

`run.sh` performs Up, then the explicit guest setup in `configure.sh`, then verification. If you use vis Up directly, run `configure.sh` once afterward.

## Observe

```sh
vm shell tutorial-02-client -- curl -v http://10.102.0.20:8080/
vm shell tutorial-02-web -- ss -ltn
vm shell tutorial-02-web -- journalctl -u tutorial-web -n 10 --no-pager
```

Expect `Hello from the office web server`. In vis, filter capture to TCP and
observe the client/server endpoints and ports. The flow view summarizes packet
metadata, not HTTP bodies. For packet-level detail use `sudo tcpdump -ni any
port 8080` in a guest while issuing another request.

## Break and repair

Stop the service with `sudo systemctl stop tutorial-web` inside the web VM.
Ping still works, but curl fails: IP reachability does not establish service
readiness. Repair with `sudo systemctl start tutorial-web`, then `verify.sh`.

## Verify and clean up

```sh
examples/02-first-service/verify.sh
examples/02-first-service/down.sh
```

Down deletes this lesson’s VMs and owned networks, and keeps cached images.

[Previous: 01](../01-first-lan/README.md) · [Course index](../README.md) · [Next: 03](../03-host-access/README.md)
