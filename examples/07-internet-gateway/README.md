<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 07 — Use an internet gateway

A private office network shares one outbound internet connection.

Prerequisites: [course setup](../README.md#prepare-the-host-and-images).
Budget: **2 vCPUs, 1024 MiB guest RAM**, plus host overhead;
shared 8-GiB virtual root image with per-VM writable layers. Build VMs use 1 GiB.

```text
client 10.107.0.10 → gateway 10.107.0.1 → egress NIC → host → internet
```

## Learn

Only the gateway has `allow_egress`. The client uses it as default router and
DNS resolver. The gateway discovers its egress interface and upstream resolver
from its own DHCP configuration; it does not assume a hard-coded QEMU address.

**NAT masquerading** rewrites private source addresses on outgoing connections.
**Connection tracking** lets reply packets follow the reverse translation.
The nftables forwarding policy permits new connections from the LAN toward the
uplink and established replies. DNS forwarding is a separate service supplied
by dnsmasq. This is outbound access; it does not publish an inbound service.

## Run

From the repository root, after preparing the shared image:

```sh
examples/07-internet-gateway/run.sh
just run examples/07-internet-gateway/vm.yaml
```

`run.sh` explicitly builds the lesson image, performs Up, and verifies it. Guest configuration runs at first boot; viz Up can also build and start this manifest once the shared parent image exists.

## Observe

```sh
vm shell tutorial-07-client -- ip route
vm shell tutorial-07-client -- curl -I https://example.com/
vm shell tutorial-07-gateway -- sudo nft list ruleset
vm shell tutorial-07-gateway -- ip -4 address
```

Expect an HTTPS response and increasing NAT counters. Viz observes the private
managed LAN; inspect the gateway with `sudo tcpdump -ni any` to compare its LAN
and uplink traffic. The final internet path depends on the host's connectivity.
Set `TUTORIAL_INTERNET_URL` to a reachable HTTPS endpoint for the verifier if
`example.com` is blocked; DNS verification still queries `example.com`.

## Break and repair

Inside the gateway run `sudo nft flush chain ip tutorial postrouting`.
New outbound connections should fail while local gateway access remains.
Restore the complete guest rules with `sudo nft -f /etc/nftables.conf` and run
`verify.sh`. Previously established connections can retain conntrack state,
so create a new curl process to test the change.

## Verify and clean up

```sh
examples/07-internet-gateway/verify.sh
examples/07-internet-gateway/down.sh
```

Down deletes this lesson’s VMs and owned networks, and keeps cached images.

[Previous: 06](../06-routing/README.md) · [Course index](../README.md) · [Next: 08](../08-persistent-data/README.md)
