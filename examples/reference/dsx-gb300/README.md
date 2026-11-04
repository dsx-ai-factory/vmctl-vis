<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# DSX / DGX SuperPOD GB300 NVL72 reference model

This model enumerates the **two-scalable-unit, 16-rack GB300 NVL72 reference
design**, with logical DSX service roles added for inspection in vmctl-viz.
Published hardware quantities and generated connection assignments have separate
provenance. It is a reference visualization, not an as-built site configuration
or a deployable infrastructure stack. A claim of 100% site accuracy would require
the factory point-to-point cable schedule, selected storage and management BOMs,
and site configuration that are not supplied by the reference documents.

Sources were reviewed on 2026-10-26. The main scale authority is NVIDIA's
[DGX SuperPOD GB300 reference architecture](https://docs.nvidia.com/pdf/dgx-spod-gb300-ra.pdf),
especially Tables 3 and 4. Rack component details also use the
[NVL72 Enterprise reference architecture](https://docs.nvidia.com/enterprise-reference-architectures/nvl72-ai-factory/latest/components.html).
That document's cluster-scale BOM is not substituted for the SuperPOD BOM.

## Files

| File | Contents |
| --- | --- |
| `vm.yaml` | Full format 0.6 topology projection: 1,510 VM-shaped resources, 4,234 device-shaped resources, and 4,468 network-shaped resources |
| `rack.yaml` | Primary inspection view: all 18 host/BlueField/BMC groups in SU 1, rack 1, with eight local fabric switches |
| `rack.py`, `rack-inventory.json` | Rack-view derivation, input hashes, and mapping back to the detailed links |
| `dpu-detail.yaml` | Connected subset of the first two host/DPU groups and their seven upstream switches |
| `overview.yaml` | Rack overview retaining all 16 racks, 74 individual fabric switches and 12 logical service roles; 4,464 links grouped into 368 bundles |
| `overview-inventory.json` | Every overview bundle mapped to its full-model links, plus input hashes and aggregation checks |
| `tray.yaml` | SU 1, rack 1, compute tray 1 subset; cable peers remain in `vm.yaml` |
| `inventory.json` | Enumerated hardware, source identifiers, logical link endpoints and rates, GPU-to-NVSwitch-chip links, service roles, assumptions, and unresolved details |
| `validation.json` | Generated resource counts and structural validation results |
| `generate.py` | Deterministic generator and structural checks; requires Python 3 and PyYAML |
| `overview.py` | Derives the overview from `vm.yaml` and `inventory.json` |

The YAML uses the existing vmctl schema without adding physical-infrastructure
fields. Its `vms`, `devices`, and `networks` are graph representations: the VM
count is not a physical-server count. Devices use `reference.invalid` image
placeholders and descriptive parameters, not executable device implementations.
InfiniBand and NVLink are represented for inspection; vmctl does not emulate
these fabrics. All network resources are external reference domains. Do not
deploy these files with stack Up.

`inventory.json` is the detailed inventory. Individual PSUs, NVMe drives and
NVSwitch chips are enumerated there rather than each becoming a separate canvas
node. The canvas groups NVLink at compute-tray/switch-tray granularity; the JSON
retains every GPU-to-switch-chip incidence. Physical port fields remain `null`
because generated endpoint IDs are not vendor faceplate port numbers.
Tray storage, power-shelf PSU and NVLink switch counts are also available as
resource annotations in Properties.

`rack.yaml` follows the local fabric grouping: host, BlueField-3, host BMC,
BlueField BMC, and one shared BlueField device per compute tray. Shared NVLink
attachments would join all 18 tray groups into one graph component, so this view
keeps rack-wide NVLink membership in Properties. The full inventory retains its
GPU-to-switch-chip topology. The rack view aggregates each tray's two OOB BMC
cables into a management segment; the link mapping records both original cables.
Ordinary NIC projections keep the local fabric switches above the tray groups.

## Hardware and fabrics

| Resource | Per compute rack | Full model |
| --- | ---: | ---: |
| Scalable units | — | 2 |
| GB300 NVL72 compute racks | — | 16, eight per SU |
| Compute trays | 18 | 288 |
| B300 GPUs | 72 | 1,152 |
| Grace CPUs | 36 | 576 |
| ConnectX-8 adapters, 800 Gb/s | 72 | 1,152 |
| BlueField-3 BF3240 DPUs | 18 | 288 |
| Host BMCs / BlueField BMCs | 18 / 18 | 288 / 288 |
| NVLink switch trays / switch chips | 9 / 18 | 144 / 288 |
| SN2201 rack OOB switches | 2 | 32 |
| Power shelves / PSUs | 8 / 48 | 128 / 768 |
| Boot NVMe drives, 1.92 TB M.2 | 18 | 288 |
| Cache NVMe drives, 3.84 TB E1.S | 72 | 1,152 |

Each compute tray has four GPUs, two Grace CPUs, four 800 Gb/s ConnectX-8
interfaces, and one BlueField with independent 400 Gb/s in-band and storage
ports. The [GB300-specific Mission Control port specification](https://docs.nvidia.com/mission-control/docs/north-south-network-deployment-guide/2.5.0/nsnetcfg-input-file-format-manifest.html#gb300-compute-tray-connections)
identifies M1/p0 as in-band, S1/p1 as storage, one RJ45 management port for each
host and BlueField BMC, and an unconnected LOM port. The two BlueField ports are
not bonded. Interface names are recorded as reference names, not discovered
device identities.

Rack positions use NVIDIA's published example
[rack provisioning layout](https://docs.nvidia.com/mission-control/docs/rack-bring-up-install/latest/config-for-provisioning/manual-addition-gb200-rack-entries.html):
compute trays at U11–U18 and U28–U37, NVLink switch trays at U19–U27,
power shelves at U6–U9 and U39–U42, and OOB switches at U44–U45.
Each power shelf contains six 5.5 kW PSUs. The PSU nameplate total is not a
facility power or redundancy specification. The example positions are not a
site-specific rack elevation.

| Fabric | Switch inventory | Enumerated logical links |
| --- | --- | ---: |
| Scale-out InfiniBand | 16 Q3400-RD leaves; 8 Q3400-RD spines; 144 × 800 Gb/s ports each | 2,304: 1,152 adapter-to-leaf and 1,152 leaf-to-spine |
| Ethernet | 8 compute leaves, 4 spines, 2 HPS leaves, 2 management leaves; SN5600 | 960 × 400 Gb/s: 576 BlueField links and 384 leaf-to-spine links |
| Out-of-band | 32 rack SN2201 switches and 2 aggregation switches of unspecified SKU | 1,200: 1,136 access links at 1 Gb/s and 64 rack uplinks at 100 Gb/s |
| Scale-up NVLink | One independent 72-GPU domain per rack | 20,736 GPU-to-switch-chip links across 16 domains |

Each GPU has 18 NVLink connections, one to each of its rack's 18 switch chips.
Each chip connects to all 72 GPUs in that rack. There is no inter-rack NVLink.
The graph's four additional shared domains are `site-oob`, `inband-services`,
`hps-rocev2`, and `customer-edge`; they are not four additional physical cables.

## Generated assignments and source conflicts

The published counts constrain the following balanced model; they do not supply
these exact cable assignments:

- Each SU has four InfiniBand rails with two leaves per rail. Racks 1–4 use
  leaf 1 and racks 5–8 use leaf 2. HCA numbers 1–4 map to model rails 1–4.
  Every leaf has 72 host-facing links and nine links to each of eight spines,
  giving 72 uplinks and a nonblocking modeled fabric.
- In-band and storage each use two compute leaves per SU with the same rack
  partition. Each leaf has 72 × 400 Gb/s endpoint links and 24 × 400 Gb/s uplinks,
  six to each spine. Management leaves also use six links per spine; HPS leaves
  use 18 links per spine. The compute Ethernet links therefore model 3:1
  oversubscription. Storage-array-facing links are unspecified.
- Each rack's host and BlueField BMCs attach to OOB1. NVLink switch BMC/COMe
  interfaces and power-shelf BMCs attach to OOB2. Each rack OOB switch has one
  100 Gb/s connection to each OOB aggregation switch. Shared management-rack
  attachments use `site-oob` because the access-switch inventory is unresolved.

Several source inconsistencies require explicit choices. The GB300 SuperPOD
PDF's older bonded-200 Gb/s text conflicts with its separate-port description
and the GB300-specific Mission Control guide; this model uses the latter's two
independent 400 Gb/s ports. The PDF's HPS figure labels 80 × 400 Gb/s uplinks,
while its prose specifies 72; this model uses 72. Other figure labels contain
scale/port discrepancies, so Tables 3 and 4 govern the two-SU switch counts.
The PDF also uses “NVL32” once when describing the 72-GPU NVLink domain; the
modeled domain is NVL72. The principal resolutions are recorded in
`inventory.json.source_resolutions`; they do not establish factory P2P wiring.

## DSX and the local fabric model

Mission Control, BCM, UFM, NMX, workload orchestration, NICo, RMS, fabric,
LaunchLayer, VMaaS, HPS and user NFS appear as logical service roles. Their
placement and instance counts remain `null`. NICo and RMS roles follow their
[NICo](https://docs.nvidia.com/infra-controller/documentation/overview/what-is-nico)
and [RMS](https://docs.nvidia.com/rms/documentation/overview/) documentation.
LaunchLayer and VMaaS are optional roles from the
[DSX IaaS guide](https://docs.nvidia.com/dsx/ncp/part-1-software-reference-guide/infrastructure-as-a-service).
These overlays do not establish that those services are installed, integrated,
or a mandatory part of the SuperPOD baseline. UFM's physical InfiniBand
attachment still needs the vendor P2P plan; the model enumerates its logical
management role, not a qualified UFM deployment.

The local fabric stack supplies the representation of shared host/BlueField
devices, device-to-network bindings, and BMC `power_target` relationships.
The generator uses only its checked-in inputs and does not read ignored deployment
snapshots. The local stack's two-ToR topology, HPE BMC profile, temporary boot
links, IP addresses, tenant identities, and VNIs are not copied.
The existing 700-host fabric stress fixture is not used as a physical reference.

## Remaining site inputs

Completing an as-built model requires the factory physical ports, cages,
breakout lanes, cable assemblies, lengths and transceiver SKUs; UFM fabric
attachments; HPS vendor, appliances, capacities and array-facing connections;
management-server BOM, HA layout and service placement; management-rack OOB
access inventory and aggregation SKU; customer-edge routing and equipment;
IP/MAC addresses, VLANs, VRFs, VNIs, PKeys and tenant policy; firmware/software
versions and boot images; and facility power, cooling/CDUs and floor layout.
Unknown values are left unresolved rather than copied from the lab or inferred
from a different reference architecture.

## Reproduce and inspect

From the repository root, regenerate the files and run their structural checks:

```sh
python3 examples/reference/dsx-gb300/generate.py
python3 examples/reference/dsx-gb300/overview.py
python3 examples/reference/dsx-gb300/rack.py
vm stack -f examples/reference/dsx-gb300/vm.yaml validate
vm stack -f examples/reference/dsx-gb300/overview.yaml validate
vm stack -f examples/reference/dsx-gb300/rack.yaml validate
```

The checks verify exact inventory counts, unique endpoint assignments, switch
port budgets, all referenced device/network/power targets, and every NVLink
GPU/chip degree and rack boundary. A passing result validates this model's
internal structure; it does not qualify a hardware deployment.

Open the host/DPU groups, rack overview, or first compute tray in the application:

```sh
target/release/vmctl-viz examples/reference/dsx-gb300/rack.yaml
target/release/vmctl-viz examples/reference/dsx-gb300/overview.yaml
target/release/vmctl-viz examples/reference/dsx-gb300/tray.yaml
```

The full `vm.yaml` also opens directly, but its 10,212 graph nodes and 23,282
edges make initial layout expensive. A native screenshot attempt exceeded the
30-second frame deadline. Use `rack.yaml` to inspect the host/DPU groups,
the overview for whole-system inventory, and the tray view for component detail.
All three derive from the full model.

Export SVGs to the ignored local `output/` directory:

```sh
mkdir -p examples/reference/dsx-gb300/output
target/release/vmctl-viz examples/reference/dsx-gb300/dpu-detail.yaml --export-diagram examples/reference/dsx-gb300/output/gb300-dpu-detail.svg
target/release/vmctl-viz examples/reference/dsx-gb300/rack.yaml --export-diagram examples/reference/dsx-gb300/output/gb300-dpu-groups.svg
target/release/vmctl-viz examples/reference/dsx-gb300/overview.yaml --export-diagram examples/reference/dsx-gb300/output/gb300-superpod-overview.svg
```

These exports show the first two host/DPU groups, all 18 groups in one rack, and
all 16 racks with every modeled fabric switch, respectively.
The unaggregated full-model SVG exceeds the application's 100,000-point canvas
limit; the whole-SuperPOD SVG therefore uses the audited rack aggregation.

Export a diagram or inspect the parsed topology without opening the desktop:

```sh
target/release/vmctl-viz examples/reference/dsx-gb300/tray.yaml --export-diagram examples/reference/dsx-gb300/tray.svg
target/release/vmctl-viz examples/reference/dsx-gb300/vm.yaml --dump
```
