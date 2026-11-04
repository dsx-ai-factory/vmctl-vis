<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# Remaining tutorial curriculum

The implemented scope is **00–09**. The following numbers are reserved for future
work; do not add empty runnable manifests or describe these lessons as available.
Each lesson should stand alone after shared image preparation. Prerequisites in
this table are concepts to understand, not stacks that must remain running.

## Planned lessons and acceptance

| Directory | Prerequisites | Scenario and new concepts | Required observable result |
| --- | --- | --- | --- |
| `10-updates-and-recovery` | 04, 09 | Evolve an application: idempotent Up, CPU/RAM restart changes, immutable drift, appended/removed NICs, diagnostics, clone/capture exercises | Unchanged Up preserves boot identity; supported changes preserve disks; guest NIC discovery and configuration are verified; recovery does not lose data |
| `11-shared-infrastructure` | 05, 09 | Split infrastructure and application stacks: external network aliases, ownership, image transfer | Deleting the app preserves shared services/network; undeclared external prerequisites fail clearly; import/export restores a usable image |
| `12-dual-stack` | 05, 06 | Add IPv6: prefixes, neighbor discovery, router advertisements, DNS A/AAAA | Verify IPv4 and IPv6 separately; expose a broken IPv6 route without calling the whole service healthy |
| `13-vlans-and-trunks` | 06, 09 | Staff/guest isolation: access ports, trunks, 802.1Q tags, inter-VLAN routing | Actual guest switching carries tagged frames; permitted paths work and forbidden paths fail |
| `14-leaf-spine-routing` | 06, 13 | Small data-center fabric: FRR, BGP, point-to-point links, ECMP, LLDP | Peers establish and routes are learned; real traffic survives an uplink outage; LLDP forwarding is explicitly configured |
| `15-vxlan-overlays` | 14 | Tenant Ethernet over routed underlay: VTEPs, VNIs, MTU | Observe inner/outer addresses and VNIs; verify tenant isolation; reproduce and fix an MTU fault |
| `16-evpn-fabric` | 15 | EVPN control plane, MAC/IP advertisements, VRFs, overlapping tenant addresses | Reachability follows learned state; same tenant addresses can coexist without leakage; withdrawn routes affect traffic |
| `17-host-network-integration` | 06, 11 | Connect a lab to an existing Ethernet environment: exports versus managed links, namespaces, external ownership | Real bidirectional traffic crosses the boundary; remove owned links/exports without deleting or reconfiguring external endpoints |
| `18-multi-host-lab` | 11, 15 | Two independently managed hosts: network pairing, WireGuard/VXLAN, architecture-native placement | Guest ARP/DHCP/IP traffic crosses the pair; peer failure is observable; teardown occurs on both hosts without a global scheduler |
| `19-pxe-provisioning` | 05, 07 | Install a blank machine: firmware, DHCP boot options, TFTP/HTTP, installation, boot order | Target moves from network boot to installed-disk boot; reboot does not reinstall it; serial logs explain failures |
| `20-bmc-and-virtual-media` | 19 | Out-of-band management: Redfish, power_target, SMBIOS, boot-once selection, virtual media and firmware packages | Authorized BMC controls the intended target even when its workload OS is down; mount/eject and boot-once behavior are demonstrated; unsupported hardware behavior is labeled |
| `21-native-devices` | 04, 10 | Small custom device before DPU complexity: device builds/OCI packages, ports, PCI addresses, interrupts/DMA, persistent device files, lifecycle grants | Two guests exercise the device; package replacement and retained state are verified; lifecycle permissions have explicit positive/negative assertions |
| `22-dpu-networking` | 13–15, 21 | Host through a modeled DPU: PF/VF, SR-IOV, representors, OVS, forwarding ownership | Actual traffic crosses the device path; removing one forwarding path isolates only that path; describe software-model and hardware-offload limits |
| `23-kubernetes-cluster` | 09, 12 | Kubernetes on VMs: node/pod/service networks, readiness and storage | Cross-node workload traffic and service discovery work; workload recovers after a node restart |
| `24-vmctl-in-kubernetes` | 17, 23 | VM runtime inside a pod: nested KVM, Multus, managed links | Multiple guest MACs traverse the pod's transit interface and reach an external service; cleanup preserves CNI-owned endpoints |
| `25-nico-provisioning` | 19, 20, 22 | Small infrastructure provisioning site: discovery, inventory, allocation, provisioning lifecycle | A modeled machine completes the documented workflow; distinguish controller state from observed machine/traffic readiness |
| `26-nico-dpf` | 22, 24, 25 | DPU provisioning and service deployment through DPF | Provision a supported DPU service and verify its resulting traffic path, including failure and recovery |
| `27-rack-management` | 20, 25 | Rack appliance management: inventory, power, firmware, management protocols | Exercise a supported management operation and inspect its observed result; label simulated behavior and unsupported operations |

Advanced lessons form branches. Do not require two physical hosts for PXE, or
require NICo to understand native devices. Start each branch from the smallest
functional topology, then compose it into the later capstones.

## Capability coverage

| vmctl capability | First treatment / planned extension |
| --- | --- |
| Host readiness, catalog selection, architecture/KVM, schema version | Course setup, 00; mixed architectures in 18 |
| Lifecycle, shell, console, logs, normalized configuration | 00; pause/unpause, clone, capture, diagnostics in 10 |
| Managed networks, NIC order/MAC/IP intent, capture | 01; live append versus restart removal and NIC capacity in 10 |
| TCP publication and independent egress NIC | 03; gateway NAT in 07 |
| Image parent layers, build/cache, arguments, first-boot env | 04; capture in 10, .vmi and OCI transfer/authentication in 11 |
| Environment source references and immutability | 04 exercise; repeat in later appliance images |
| DHCP/DNS and routing supplied by guests | 05–07; IPv6 in 12 |
| Volumes, safe initialization, retention, explicit deletion | 08–09; read-only attachment exercise in 10 |
| Dependencies, readiness versus health | 00/09; guest-agent/HTTP-vsock/cloud-init probe variants in 10 and 19 |
| External network references and separate ownership | 11 |
| MTU and LLDP options | 14–15 |
| Exports, managed links, cross-host network pairing | 17–18 |
| Firmware packages, SMBIOS, NIC/machine/CPU model overrides | 18–20 |
| power_target and virtual media | 20 |
| Device build/image, bindings, parameters supported by selected release, PCI layout, device state/lifecycle | 21; specialized NIC behavior in 22 |
| Device peer pairing across hosts | Extension to 18/21 |
| Nested virtualization and external platform integration | 23–27 |

Use the installed target release's accepted schema. The editor can contain
fields ahead of a particular vmctl checkout; editor parsing alone is not
acceptance. Keep legacy schema syntax in reference documentation rather than
teaching several manifest formats in the main path. Record any newly discovered
capability here instead of silently expanding a beginner lesson.

## Implementation sequence

1. Start from the tested 00–09 foundation and clean-catalog bootstrap recorded
   in [VALIDATION.md](VALIDATION.md). Recheck compatibility when vmctl changes.
2. Implement 10–13: operational changes, composition, IPv6, and VLANs.
3. Implement 14–16 with a small real routed fabric. Reuse maintained vmctl FRR
   library components where practical, but keep image inputs pinned and available.
4. Implement host integration and provisioning branches, 17–20.
5. Build device and Kubernetes foundations, 21–24, before NICo/DPF/RMS capstones.

NICo/DPF/RMS lessons may require authenticated assets and large resources. Keep
those requirements explicit and outside the beginner path. Do not copy unresolved
paths from another checkout and call the resulting topology a runnable lab.

## Definition of done for each lesson

- Number-prefixed directory with README, real manifest, run/verify/down scripts,
  and only the image/configuration assets it needs.
- Scenario, conceptual prerequisites, topology/address plan, resource budget,
  exact image preparation, CLI and vis workflow, expected observations, a fault
  exercise, repair, and scoped cleanup.
- Functional assertions for advertised behavior, including blocked paths where
  isolation is taught. Inventory, a green process state, and animated traffic do
  not by themselves prove end-to-end service behavior.
- Successful initial start and cold restart; persistence checks where relevant;
  all test-created VMs/networks/devices removed, including on failure.
- Record exact vmctl/host requirements and tested results in VALIDATION.md.
  Add the lesson to the index and runner, and link its predecessor/successor.
- Keep unrelated editor regression fixtures under tests/fixtures. A tutorial
  topology is free to evolve without silently changing layout test coverage.
