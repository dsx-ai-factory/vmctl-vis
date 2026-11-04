<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 05 — Automatic addressing and names

An office workstation obtains its configuration from a DHCP/DNS appliance.

Prerequisites: [course setup](../README.md#prepare-the-host-and-images).
Budget: **2 vCPUs, 1024 MiB guest RAM**, plus host overhead;
shared 8-GiB virtual root image with per-VM writable layers. Build VMs use 1 GiB.

```text
client DHCP 10.105.0.100–150 ── LAN ── services 10.105.0.2
```

## Learn

**DHCP** assigns an address lease and distributes settings such as DNS servers.
Its initial broadcast reaches only this layer-2 segment. The service has a fixed
address; the client has no static `ip` or `ADDRESS1` declaration.

**DNS** maps `web.lab.test` to `10.105.0.2`. dnsmasq supplies both functions in
this small appliance. The DHCP scope deliberately supplies no default gateway:
this lab teaches local addressing and names before adding routing. No web
server runs here; the DNS record alone does not create one.

## Run

From the repository root, after preparing the shared image:

```sh
examples/05-dhcp-and-dns/run.sh
just run examples/05-dhcp-and-dns/vm.yaml
```

`run.sh` explicitly builds the lesson image, performs Up, and verifies it. Guest configuration runs at first boot; viz Up can also build and start this manifest once the shared parent image exists.

## Observe

```sh
vm shell tutorial-05-client -- ip -4 address
vm shell tutorial-05-client -- resolvectl status
vm shell tutorial-05-client -- getent ahostsv4 web.lab.test
vm shell tutorial-05-services -- sudo cat /var/lib/misc/dnsmasq.leases
```

Expect a client address in the lease range and DNS answer `10.105.0.2`.
In viz, look for UDP ports 67/68 and 53. Capture must be started before renewing
the client lease to observe that exchange; `sudo networkctl renew INTERFACE`
inside the client requests renewal, which may be unicast rather than a complete
initial discover/offer/request/ack exchange.

## Break and repair

Stop dnsmasq on the service VM. The client's existing IP lease may keep working;
DNS queries using `dig +tries=1 +time=2 @10.105.0.2 web.lab.test` should fail.
Restart dnsmasq, repeat the query, and run `verify.sh`. A cached DNS answer or
unexpired lease is not proof that the server is currently available.

## Verify and clean up

```sh
examples/05-dhcp-and-dns/verify.sh
examples/05-dhcp-and-dns/down.sh
```

Down deletes this lesson’s VMs and owned networks, and keeps cached images.

[Previous: 04](../04-reusable-images/README.md) · [Course index](../README.md) · [Next: 06](../06-routing/README.md)
