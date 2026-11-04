<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 01 — Your first LAN

Two office computers connected to the same Ethernet switch.

Prerequisites: [course setup](../README.md#prepare-the-host-and-images).
Budget: **2 vCPUs, 1024 MiB guest RAM**, plus host overhead;
shared 8-GiB virtual root image with per-VM writable layers. Build VMs use 1 GiB.

```text
alice 10.101.0.10/24 ── LAN ── bob 10.101.0.20/24
```

## Learn

A vmctl network is a flat **layer-2 Ethernet segment**. A **MAC address** identifies
an interface on that segment. An **IPv4 address** identifies an IP endpoint;
`/24` means the first 24 bits are the subnet prefix. Both machines consider
`10.101.0.0/24` directly connected, so no router is needed.

The NIC `ip` field records intent. `configure.sh` explicitly configures the guest
using the MAC address, not an assumed interface name. Inspect
[`network.sh`](../_shared/base/network.sh): it writes a systemd-networkd file,
reloads networkd, and waits for the address. This configuration survives reboot.

**ARP** discovers the destination MAC before an IPv4 packet can be sent.
**ICMP echo** is what `ping` uses to test reachability.

## Run

From the repository root, after preparing the shared image:

```sh
examples/01-first-lan/run.sh
just run examples/01-first-lan/vm.yaml
```

`run.sh` performs Up, then the explicit guest setup in `configure.sh`, then verification. If you use viz Up directly, run `configure.sh` once afterward.

## Observe

```sh
vm shell tutorial-01-alice -- ip -4 address
vm shell tutorial-01-alice -- ip route
vm shell tutorial-01-alice -- ping -c 3 10.101.0.20
vm shell tutorial-01-alice -- ip neigh
```

Start viz **Network → Start capture**, then repeat the ping. To see a fresh ARP
exchange, run `sudo ip neigh flush all` inside Alice before pinging. The capture
should show ARP followed by ICMP request/reply traffic; Alice's neighbor entry
should contain Bob's MAC `02:00:01:00:02:01`.

## Break and repair

Inside Bob's terminal, discover the interface with `ip -br link`, then remove
its address with `sudo ip address del 10.101.0.20/24 dev INTERFACE`. Alice's
ping should fail, while Bob's vsock terminal remains usable. Restore the
configuration from the host with `examples/01-first-lan/configure.sh`, then
rerun `verify.sh`. This separates guest IP configuration from VM management.

## Verify and clean up

```sh
examples/01-first-lan/verify.sh
examples/01-first-lan/down.sh
```

Down deletes this lesson’s VMs and owned networks, and keeps cached images.

[Previous: 00](../00-first-vm/README.md) · [Course index](../README.md) · [Next: 02](../02-first-service/README.md)
