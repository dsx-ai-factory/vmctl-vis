<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 04 — Build a reusable appliance

Two offices use the same web-server image with different welcome messages.

Prerequisites: [course setup](../README.md#prepare-the-host-and-images).
Budget: **2 vCPUs, 1024 MiB guest RAM**, plus host overhead;
shared 8-GiB virtual root image with per-VM writable layers. Build VMs use 1 GiB.

```text
west 10.104.0.10:8080 ── LAN ── east 10.104.0.20:8080
```

## Learn

The earlier setup changed individual VM disks. Here the manifest declares an
**image recipe** derived from `tutorial/base:latest`. Both VMs use the same tag
and identical build inputs, so `vm stack build` builds it once. The recipe,
scripts, build arguments, and parent image participate in cache identity.

[`image/Image.pkr.hcl`](image/Image.pkr.hcl) installs a first-boot script.
The `service_label` build argument is shared by every VM using that image.
`env.MESSAGE` is a per-VM value delivered through `/etc/vm/environment`.
[`configure.sh`](image/guest/configure.sh) combines them and configures networking.
These are plaintext configuration values, not a secret store.

Parents must already be present. The CLI's plain `stack up` does not build
these images; `run.sh` explicitly builds before Up. Vis Up prepares declared
images as part of its launcher workflow.

## Run

From the repository root, after preparing the shared image:

```sh
examples/04-reusable-images/run.sh
just run examples/04-reusable-images/vm.yaml
```

`run.sh` explicitly builds the lesson image, performs Up, and verifies it. Guest configuration runs at first boot; vis Up can also build and start this manifest once the shared parent image exists.

## Observe

```sh
vm stack build -f examples/04-reusable-images/vm.yaml
vm image layers tutorial-04/appliance:latest
vm shell tutorial-04-west -- curl -s http://10.104.0.20:8080/
vm shell tutorial-04-east -- curl -s http://10.104.0.10:8080/
```

Expect the opposite office's message on each request. Repeat the build and
observe cache reuse. Stop/start the VMs and verify that their configured services
return without rerunning a host-side configuration script.

## Break and repair

Edit `env.MESSAGE` in one VM and try Up: existing guest environment is immutable,
so vmctl should report drift. Restore the original YAML to keep the existing VM,
or Down and rerun to apply the new first-boot value. Restore the checked-in
message before running `verify.sh`. As an extension, use `valueFrom: {env:
OFFICE_MESSAGE}` with that host variable exported; validation preserves the
reference, while Up resolves it.

## Verify and clean up

```sh
examples/04-reusable-images/verify.sh
examples/04-reusable-images/down.sh
```

Down deletes this lesson’s VMs and owned networks, and keeps cached images.

[Previous: 03](../03-host-access/README.md) · [Course index](../README.md) · [Next: 05](../05-dhcp-and-dns/README.md)
