<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 08 — Keep application data

A file server retains its documents when its VM is replaced.

Prerequisites: [course setup](../README.md#prepare-the-host-and-images).
Budget: **1 vCPU, 512 MiB guest RAM**, plus host overhead;
shared 8-GiB virtual root image with per-VM writable layers. Build VMs use 1 GiB.
This lesson additionally owns one sparse 1-GiB data volume.

```text
host :28088 → files VM :8080 → named 1-GiB data volume
               │
       office LAN 10.108.0.10/24
```

## Learn

A named volume has a separate lifetime from the VM's writable root disk. vmctl
attaches an unformatted block device; the **guest** creates and mounts its
filesystem. [`volume.sh`](../_shared/base/volume.sh) requires exactly one 1-GiB
vmctl-identified disk, creates ext4 only when no signature exists, and refuses
an unfamiliar filesystem. It mounts by filesystem UUID and writes `/etc/fstab`.

This is a disposable tutorial data volume; the explicit size/identity checks
prevent the example from formatting its root disk. It is not a shared disk or
a storage replication service. Only one VM may attach the volume at a time.

The server has an office-LAN address and publishes HTTP to host loopback using
its separate egress NIC, as in 03. The data volume does not change either network
path. This NIC layout also avoids the tested vmctl build's PCI slot conflict
between egress and a volume on guests with no managed NICs.

## Run

From the repository root, after preparing the shared image:

```sh
examples/08-persistent-data/run.sh
just run examples/08-persistent-data/vm.yaml
```

`run.sh` explicitly builds the lesson image, performs Up, and verifies it. Guest configuration runs at first boot; vis Up can also build and start this manifest once the shared parent image exists.

## Observe

```sh
vm volume list
vm shell tutorial-08-files -- lsblk -f
vm shell tutorial-08-files -- findmnt /srv/data
curl http://127.0.0.1:28088/
```

Expect the page `This file lives on a named volume`. Add a separate file:

```sh
printf 'keep this document\n' | vm shell tutorial-08-files -- sudo tee /srv/data/retained.txt
vm shell tutorial-08-files -- sudo sync
examples/08-persistent-data/down.sh
examples/08-persistent-data/run.sh
curl http://127.0.0.1:28088/retained.txt
```

The VM root disk was replaced; the document should still be present.

## Break and repair

Stop `tutorial-web` to simulate an application outage. The mounted data is
still accessible in the guest. Restart the service and rerun verification.
Ordinary Down keeps the volume; `down.sh --volumes` intentionally deletes it
and the documents. The full course check tests retention across destruction
and then explicitly removes its test-owned volume.

## Verify and clean up

```sh
examples/08-persistent-data/verify.sh
examples/08-persistent-data/down.sh
```

Down deletes this lesson’s VMs and owned networks, and keeps cached images. It also keeps the data volume. Use `examples/08-persistent-data/down.sh --volumes` to delete that volume explicitly.

[Previous: 07](../07-internet-gateway/README.md) · [Course index](../README.md) · [Next: 09](../09-office-application/README.md)
