<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 06 — Route between subnets

An office workstation accesses a separate server network.

Prerequisites: [course setup](../README.md#prepare-the-host-and-images).
Budget: **3 vCPUs, 1536 MiB guest RAM**, plus host overhead;
shared 8-GiB virtual root image with per-VM writable layers. Build VMs use 1 GiB.

```text
client 10.106.1.10 → router .1 | .1 → server 10.106.2.20
```

## Learn

The office and server networks are separate Ethernet segments and IP subnets.
The router has one NIC in each. Endpoints send off-subnet traffic to a
**default gateway**; the router forwards it using its routing table. The return
path needs a route too. The router preserves source/destination IP addresses
here: no NAT is configured.

The image configures addresses by MAC and enables persistent IPv4 forwarding
only for the router role. `depends_on` starts that appliance before the endpoints;
it does not draw a packet path or configure guest routes by itself.

## Run

From the repository root, after preparing the shared image:

```sh
examples/06-routing/run.sh
just run examples/06-routing/vm.yaml
```

`run.sh` explicitly builds the lesson image, performs Up, and verifies it. Guest configuration runs at first boot; vis Up can also build and start this manifest once the shared parent image exists.

## Observe

```sh
vm shell tutorial-06-client -- ip route
vm shell tutorial-06-router -- ip route
vm shell tutorial-06-client -- traceroute -n -I 10.106.2.20
vm shell tutorial-06-server -- ping -c 3 10.106.1.10
```

Observe traffic on both networks in vis. Each hop has its own Ethernet source
and destination, while the endpoint IP addresses are retained. Traceroute
should show `10.106.1.1` before the destination; TTL limits expose router hops.

## Break and repair

Inside the router run `sudo sysctl -w net.ipv4.ip_forward=0`. Each endpoint
can still ping its local gateway, but cross-subnet ping should fail. Restore
`sudo sysctl -w net.ipv4.ip_forward=1` and rerun `verify.sh`. Alternatively remove
the server's default route, observe the missing return path, then restore it
with `sudo ip route replace default via 10.106.2.1`.

## Verify and clean up

```sh
examples/06-routing/verify.sh
examples/06-routing/down.sh
```

Down deletes this lesson’s VMs and owned networks, and keeps cached images.

[Previous: 05](../05-dhcp-and-dns/README.md) · [Course index](../README.md) · [Next: 07](../07-internet-gateway/README.md)
