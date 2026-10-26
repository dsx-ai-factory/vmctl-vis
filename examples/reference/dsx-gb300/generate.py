#!/usr/bin/env python3
"""Build a fully enumerated, non-deployable GB300 reference visualization.

Published quantities and generated cable assignments have separate provenance.
No vendor physical port numbers, addresses, VFs, or PCI addresses are fabricated.
"""
from collections import Counter
from pathlib import Path
import hashlib
import json
import yaml

ROOT = Path(__file__).resolve().parent
SOURCES = {
    "superpod": "https://docs.nvidia.com/pdf/dgx-spod-gb300-ra.pdf",
    "gb300_ports": "https://docs.nvidia.com/mission-control/docs/north-south-network-deployment-guide/2.5.0/nsnetcfg-input-file-format-manifest.html#gb300-compute-tray-connections",
    "rack_positions": "https://docs.nvidia.com/mission-control/docs/rack-bring-up-install/latest/config-for-provisioning/manual-addition-gb200-rack-entries.html",
    "rack_hardware": "https://docs.nvidia.com/enterprise-reference-architectures/nvl72-ai-factory/latest/components.html",
    "hca_names": "https://docs.nvidia.com/dgx/dgxgb200-user-guide/networking.html#network-interface-names",
    "nico": "https://docs.nvidia.com/infra-controller/documentation/overview/what-is-nico",
    "rms": "https://docs.nvidia.com/rms/documentation/overview/",
    "dsx_iaas": "https://docs.nvidia.com/dsx/ncp/part-1-software-reference-guide/infrastructure-as-a-service",
}
HEADER = """# DSX / DGX SuperPOD GB300 NVL72 reference model: 2 SUs, 16 racks.
# Visualization only. All reference.invalid images are non-executable placeholders.
# Published hardware quantities; generated balanced logical cable assignments.
# Port IDs below are model IDs, NOT vendor faceplate/cage/physical port numbers.
# Factory P2P, site BOM, addressing and storage/control placement are unresolved.
# IB and NVLink use graph projections; vmctl does not emulate these fabrics.
# See README.md and inventory.json for provenance, scope and unresolved details.
# Source: https://docs.nvidia.com/pdf/dgx-spod-gb300-ra.pdf
"""
stack = {"version": "0.6", "name": "dsx-gb300-2su-reference", "networks": {}, "devices": {}, "vms": {}}
inventory = {
    "model": "DGX SuperPOD GB300 NVL72 with DSX service roles",
    "scope": "reference-design; not as-built; not deployable",
    "review_date": "2026-10-26",
    "sources": SOURCES,
    "scale": {"scalable_units": 2, "racks_per_scalable_unit": 8},
    "port_assignment": "generated logical endpoint IDs; physical ports, cages and cable assemblies unspecified",
    "assignments": {
        "ib_leaf_partition": "Racks 1-4 -> leaf 1; racks 5-8 -> leaf 2 in each SU/rail",
        "hca_rail_mapping": "HCA 1-4 -> rail 1-4; generated numbering",
        "ib_uplinks": "9 x 800G from each of 16 leaves to each of 8 spines",
        "ethernet_partition": "Racks 1-4 -> leaf 1; racks 5-8 -> leaf 2, independently for inband/storage",
        "ethernet_uplinks": "6 x 400G per compute/management leaf-spine pair; 18 x 400G per HPS leaf-spine pair",
        "oob_partition": "Host/BF3 BMCs -> rack OOB1; NVSwitch management and power BMCs -> rack OOB2",
        "oob_uplinks": "1 x 100G per rack OOB switch to each OOB aggregation spine",
        "site_oob": "External logical domain for shared switch/service management; management-rack access switches unspecified",
        "software": "Service roles are logical endpoints, not installed instances or physical servers",
        "rack_positions": "Published example RU layout from rack_positions; not an observed factory rack inventory",
    },
    "unresolved": [
        "Factory P2P physical ports, cage/breakout lanes, cable assemblies, lengths and transceiver SKUs",
        "HPS vendor, appliances, capacity, array-facing cabling and storage implementation",
        "Management/server BOM, HA deployment and DSX service placement",
        "Shared management-rack OOB access switch inventory and switch-management cabling",
        "UFM appliance count, InfiniBand management attachments and reserved fabric ports require a vendor cabling plan",
        "OOB aggregation hardware SKU and northbound port assignments",
        "Customer-edge equipment, ports, routing, firewalls and WAN connections",
        "IP/MAC addresses, VLANs, VRFs, VNIs, tenant allocations, PKeys and network policy",
        "Firmware/software releases, boot images and production configuration",
        "Facility power feeds, redundancy, cooling/CDUs, water, rack TDP and floor layout",
    ],
    "source_resolutions": [
        "GB300-specific Mission Control ports override stale bonded-200G text: one BF3, separate 400G p0/p1, no bond",
        "SuperPOD Tables 3/4 supply scale counts; Enterprise RA supplies only rack hardware quantities",
        "Storage-array leaf uplinks use RA prose 72 x 400G; figure's 80 x 400G label is inconsistent",
        "NVLink domain is 72 GPUs in one rack; no inter-rack NVLink",
    ],
    "assets": {}, "links": [], "nvlink_links": [], "service_roles": {},
}
port_counts = Counter()


def asset(name, kind, source="superpod", **facts):
    assert name not in inventory["assets"], name
    inventory["assets"][name] = {"kind": kind, "source": source, **facts}


def device(name, model, **facts):
    # These parameters are factual annotations, not a real native-device API.
    stack["devices"][name] = {
        "image": f"reference.invalid/dsx/{model}:reference",
        "parameters": {k: str(v) for k, v in facts.items()},
    }


def vm(name, model, **facts):
    stack["vms"][name] = {
        "image": f"reference.invalid/dsx/{model}:reference",
        "nics": [], "allow_egress": False, "wait_ready": False,
        "env": {k.upper(): {"value": str(v)} for k, v in facts.items()},
    }
    return stack["vms"][name]


def bind(name, binding, source, port, network=None):
    cfg = {"source": source, "port": port}
    if network:
        cfg["network"] = network
    bindings = stack["vms"][name].setdefault("devices", {})
    assert binding not in bindings, (name, binding)
    bindings[binding] = cfg


def domain(name):
    # External domains avoid implying a synthetic Ethernet bridge MTU for IB.
    stack["networks"].setdefault(name, {"name": name, "external": True})
    return name


def domain_nic(node, name):
    stack["vms"][node]["nics"].append({"network": domain(name)})


def switch(name, model, kind, source="superpod", **facts):
    asset(name, kind, source, model=model, **facts)
    vm(name, model, role=kind, **facts)
    device(name + "-ports", model + "-ports", **facts)
    domain_nic(name, "site-oob")


def port(node, role):
    port_counts[node] += 1
    return f"{role}-{port_counts[node]:03d}"


def cable(a, ap, b, bp, fabric, gbps, a_device=None, b_device=None):
    name = f"{fabric}-{len(inventory['links']) + 1:05d}"
    domain(name)
    # Host HCAs/BF3 use a shared device, like the local Netris stack.
    # Switch ports use a per-switch device to avoid fake ordinary VM NIC limits.
    bind(a, ap, a_device or a + "-ports", ap, name)
    bind(b, bp, b_device or b + "-ports", bp, name)
    inventory["links"].append({
        "id": name, "fabric": fabric, "rate_gbps": gbps,
        "a": a, "a_port": ap, "b": b, "b_port": bp,
        "assignment": "generated", "physical_port_a": None, "physical_port_b": None,
    })


def oob_endpoint(node, label, target, kind, rack, **facts):
    asset(node, kind, rack=rack, **facts)
    vm(node, label, role=kind, rack=rack)
    device(node + "-ports", "management-ports")
    if target:
        stack["vms"][node]["power_target"] = target


def build():
    for spine in range(1, 9):
        switch(f"ib-spine-{spine:02}", "q3400-rd", "ib_spine", port_count=144, port_gbps=800)
    for spine in range(1, 5):
        switch(f"eth-spine-{spine:02}", "sn5600", "ethernet_spine", cages=64, cage_gbps=800)
    for i in range(1, 3):
        switch(f"oob-spine-{i:02}", "oob-aggregation", "oob_aggregation", hardware_sku="Unspecified")
        for role, up in (("hps-leaf", 18), ("mgmt-leaf", 6)):
            name = f"{role}-{i:02}"
            switch(name, "sn5600", role.replace("-", "_"), cages=64, cage_gbps=800, uplinks_400g=up * 4)
            for s in range(1, 5):
                other = f"eth-spine-{s:02}"
                for _ in range(up):
                    cable(name, port(name, "uplink"), other, port(other, "downlink"), "eth", 400)
            domain_nic(name, "hps-rocev2" if role == "hps-leaf" else "inband-services")
            if role == "mgmt-leaf":
                domain_nic(name, "customer-edge")

    hca_ifnames = ("ibp3s0", "ibP2p3s0", "ibP16p3s0", "ibP18p3s0")
    tray_units = list(range(11, 19)) + list(range(28, 38))
    power_units = list(range(6, 10)) + list(range(39, 43))
    for su in range(1, 3):
        for rail in range(1, 5):
            for leaf in range(1, 3):
                name = f"s{su:02}-ib-r{rail}-leaf-{leaf}"
                switch(name, "q3400-rd", "ib_leaf", su=su, rail=rail,
                       endpoint_ports=72, uplink_ports=72, port_gbps=800)
                for spine in range(1, 9):
                    other = f"ib-spine-{spine:02}"
                    for _ in range(9):
                        cable(name, port(name, "uplink"), other, port(other, "downlink"), "ib", 800)
        for role in ("inband", "storage"):
            for leaf in range(1, 3):
                name = f"s{su:02}-{role}-leaf-{leaf}"
                switch(name, "sn5600", "ethernet_compute_leaf", su=su, role_segment=role,
                       endpoint_ports=72, uplink_ports=24, port_gbps=400)
                for spine in range(1, 5):
                    other = f"eth-spine-{spine:02}"
                    for _ in range(6):
                        cable(name, port(name, "uplink"), other, port(other, "downlink"), "eth", 400)

        for r in range(1, 9):
            rack = f"s{su:02}-r{r:02}"
            asset(rack, "rack", "rack_hardware", model="GB300 NVL72", su=su, rack_number=r)
            leaf = 1 if r <= 4 else 2
            oob1, oob2 = rack + "-oob1", rack + "-oob2"
            for i, oob in enumerate((oob1, oob2), 1):
                switch(oob, "sn2201", "rack_oob", "rack_hardware", rack=rack, ru=43+i,
                       ru_source="rack_positions", access_ports=48, access_gbps=1)
                for s in range(1, 3):
                    other = f"oob-spine-{s:02}"
                    cable(oob, port(oob, "uplink"), other, port(other, "rack"), "oob", 100)

            for n in range(1, 10):
                name = f"{rack}-nvs{n:02}"
                asset(name, "nvlink_switch_tray", rack=rack, ru=18+n, chips=2, ru_source="rack_positions")
                device(name, "nvlink5-switch-tray", chips=2, gpu_ports_per_chip=72)
                vm(name, "nvlink-switch-management", rack=rack, ru=18+n, chip_count=2,
                   gpu_links_per_chip=72, management_ports="BMC, COMe0, COMe1; 1G RJ45")
                bind(name, "control", name, "control")
                device(name + "-ports", "management-ports")
                for label in ("bmc", "come0", "come1"):
                    cable(name, label, oob2, port(oob2, "access"), "oob", 1)
                for chip in (1, 2):
                    asset(f"{name}-chip{chip}", "nvlink_switch_chip", rack=rack, tray=name, gpu_links=72)
            for p in range(1, 9):
                name = f"{rack}-power{p:02}"
                asset(name, "power_shelf", rack=rack, ru=power_units[p-1], psu_count=6, psu_rating_kw=5.5,
                      ru_source="rack_positions")
                vm(name, "power-shelf-bmc", rack=rack, ru=power_units[p-1], psu_count=6, psu_rating_kw=5.5)
                device(name + "-ports", "management-ports")
                cable(name, "bmc", oob2, port(oob2, "access"), "oob", 1)
                for psu in range(1, 7):
                    asset(f"{name}-psu{psu}", "psu", rack=rack, shelf=name, rating_kw=5.5)

            for tray in range(1, 19):
                name = f"{rack}-t{tray:02}"
                ru = tray_units[tray-1]
                host, dpu = name + "-host", name + "-bf3"
                asset(name, "compute_tray", rack=rack, ru=ru, gpus=4, grace_cpus=2,
                      hcas=4, bluefields=1, boot_nvme_tb=1.92, cache_nvme_count=4, cache_nvme_each_tb=3.84,
                      ru_source="rack_positions")
                vm(host, "gb300-compute-tray", rack=rack, tray=tray, ru=ru, gpu_count=4, grace_cpu_count=2,
                   lom="Unconnected", boot_nvme_count=1, boot_nvme_tb=1.92,
                   cache_nvme_count=4, cache_nvme_each_tb=3.84, cache_raid="RAID0")
                stack["vms"][host]["arch"] = "aarch64"
                for cpu in (1, 2):
                    cid = f"{name}-cpu{cpu}"
                    asset(cid, "grace_cpu", rack=rack, tray=name, superchip=cpu)
                    device(cid, "grace-cpu", superchip=cpu)
                    bind(host, f"cpu{cpu}", cid, "host")
                for gpu in range(1, 5):
                    gid = f"{name}-gpu{gpu}"
                    asset(gid, "gpu", rack=rack, tray=name, model="B300", superchip=(gpu-1)//2+1,
                          nvlink_links=18, nvlink_bandwidth_TB_per_second=1.8)
                    device(gid, "b300-gpu", nvlink_links=18, nvlink_bandwidth_TB_per_second=1.8)
                    bind(host, f"gpu{gpu}", gid, "host")
                    for n in range(1, 10):
                        for chip in (1, 2):
                            inventory["nvlink_links"].append({"gpu": gid, "switch_chip": f"{rack}-nvs{n:02}-chip{chip}", "links": 1})
                for n in range(1, 10):
                    bind(host, f"nvl{n:02}-8links", f"{rack}-nvs{n:02}", f"tray{tray:02}")
                for hca in range(1, 5):
                    hid = f"{name}-cx8-{hca}"
                    asset(hid, "connectx8", "hca_names", rack=rack, tray=name, interface=hca_ifnames[hca-1],
                          rail=hca, rail_assignment="generated", port_gbps=800)
                    device(hid, "connectx8", interface=hca_ifnames[hca-1], rail=hca, port_gbps=800)
                    dest = f"s{su:02}-ib-r{hca}-leaf-{leaf}"
                    cable(host, f"hca{hca}", dest, port(dest, "endpoint"), "ib", 800, a_device=hid)
                asset(dpu, "bluefield3", "gb300_ports", rack=rack, tray=name, model="BF3240", ports=2, port_gbps=400, bonding=False)
                device(dpu, "bluefield3", ports=2, port_gbps=400, m1="enP22p3s0f0np0", s1="enP22p3s0f1np1")
                vm(dpu, "bluefield3", rack=rack, tray=tray, m1="In-band 400G", s1="Storage 400G")
                stack["vms"][dpu]["arch"] = "aarch64"
                bind(host, "bf3", dpu, "host")
                for role, label in (("inband", "p0-m1"), ("storage", "p1-s1")):
                    dest = f"s{su:02}-{role}-leaf-{leaf}"
                    cable(dpu, label, dest, port(dest, "endpoint"), "eth", 400, a_device=dpu)
                for role, target in (("host-bmc", host), ("bf3-bmc", dpu)):
                    bmc = name + "-" + role
                    oob_endpoint(bmc, role, target, role.replace("-", "_"), rack, tray=name)
                    cable(bmc, "rj45", oob1, port(oob1, "access"), "oob", 1)
                for disk in range(1, 6):
                    asset(f"{name}-nvme{disk}", "nvme", rack=rack, tray=name,
                          form_factor="M.2" if disk == 1 else "E1.S",
                          capacity_tb=1.92 if disk == 1 else 3.84,
                          purpose="boot" if disk == 1 else "cache", raid="none" if disk == 1 else "RAID0")

    # Logical software roles: no fake physical cluster/server/HA counts.
    roles = {
        "mission-control": ("SuperPOD operations", "superpod", ["inband-services"]),
        "bcm": ("Provisioning", "superpod", ["inband-services", "site-oob"]),
        "ufm": ("InfiniBand management", "superpod", ["inband-services", "site-oob"]),
        "nmx": ("NVLink management", "superpod", ["inband-services", "site-oob"]),
        "runai-slurm": ("Workload orchestration", "superpod", ["inband-services"]),
        "dsx-nico": ("Bare-metal lifecycle", "nico", ["inband-services", "site-oob"]),
        "dsx-rms": ("Rack management", "rms", ["inband-services", "site-oob"]),
        "netris": ("Network automation", "local_netris", ["inband-services", "site-oob"]),
        "launchlayer": ("Optional compute service", "dsx_iaas", ["inband-services"]),
        "vmaas": ("Optional VM service", "dsx_iaas", ["inband-services"]),
        "hps": ("RoCEv2 storage", "superpod", ["hps-rocev2"]),
        "user-nfs": ("NFS user storage", "superpod", ["inband-services"]),
    }
    for name, (role, source, domains) in roles.items():
        inventory["service_roles"][name] = {"role": role, "source": source, "placement": None, "instance_count": None}
        if name == "ufm":
            inventory["service_roles"][name]["ib_attachment"] = None
        vm(name, "logical-service", role=role, placement="Unspecified")
        for net in domains:
            domain_nic(name, net)


def verify():
    counts = Counter(a["kind"] for a in inventory["assets"].values())
    expected = {"rack": 16, "compute_tray": 288, "gpu": 1152, "grace_cpu": 576,
                "connectx8": 1152, "bluefield3": 288, "host_bmc": 288, "bf3_bmc": 288,
                "nvlink_switch_tray": 144, "nvlink_switch_chip": 288, "power_shelf": 128,
                "psu": 768, "nvme": 1440, "ib_leaf": 16, "ib_spine": 8,
                "ethernet_compute_leaf": 8, "ethernet_spine": 4, "hps_leaf": 2,
                "mgmt_leaf": 2, "oob_aggregation": 2, "rack_oob": 32}
    assert dict(counts) == expected, (counts, expected)
    incidence = Counter()
    endpoints = set()
    for link in inventory["links"]:
        for side in ("a", "b"):
            node, endpoint = link[side], link[side + "_port"]
            assert (node, endpoint) not in endpoints, (node, endpoint)
            endpoints.add((node, endpoint))
            incidence[node] += 1
    for name, a in inventory["assets"].items():
        if a["kind"] in ("ib_leaf", "ib_spine"):
            assert incidence[name] == 144, (name, incidence[name])
        if a["kind"] == "ethernet_compute_leaf":
            assert incidence[name] == 96
        if a["kind"] == "ethernet_spine":
            assert incidence[name] == 96
        if a["kind"] == "rack_oob":
            assert incidence[name] in (37, 38)
    gpu_degree, chip_degree = Counter(), Counter()
    for link in inventory["nvlink_links"]:
        gpu, chip = link["gpu"], link["switch_chip"]
        assert inventory["assets"][gpu]["rack"] == inventory["assets"][chip]["rack"]
        gpu_degree[gpu] += 1
        chip_degree[chip] += 1
    assert len(inventory["nvlink_links"]) == 20736
    assert len(gpu_degree) == 1152 and set(gpu_degree.values()) == {18}
    assert len(chip_degree) == 288 and set(chip_degree.values()) == {72}
    device_ports = set()
    for name, node in stack["vms"].items():
        assert len(node["nics"]) <= 33
        for binding in node.get("devices", {}).values():
            endpoint = binding["source"], binding["port"]
            assert endpoint not in device_ports, endpoint
            device_ports.add(endpoint)
            assert binding["source"] in stack["devices"]
            assert not binding.get("network") or binding["network"] in stack["networks"]
        if node.get("power_target"):
            assert node["power_target"] in stack["vms"]
    return {"hardware_counts": dict(counts), "links_by_fabric": dict(Counter(l["fabric"] for l in inventory["links"])),
            "nvlink_logical_links": len(inventory["nvlink_links"]),
            "stack_resources": {k: len(stack[k]) for k in ("vms", "devices", "networks")},
            "structural_checks": "passed", "site_exact": False}


def main():
    build()
    report = verify()
    inventory["summary"] = report
    local = ROOT.parents[1] / "scenarios/netris-spark5/output/source.yaml"
    if local.exists():
        inventory["local_model_source"] = {"path": local.relative_to(ROOT.parents[2]).as_posix(),
                                           "sha256": hashlib.sha256(local.read_bytes()).hexdigest()}
    (ROOT / "vm.yaml").write_text(HEADER + yaml.safe_dump(stack, sort_keys=False, width=120))
    (ROOT / "inventory.json").write_text(json.dumps(inventory, indent=2) + "\n")
    (ROOT / "validation.json").write_text(json.dumps(report, indent=2) + "\n")
    # A faithful subset for inspecting all tray endpoints without fitting 16 racks.
    prefix = "s01-r01-t01"
    nodes = {k: v for k, v in stack["vms"].items() if k.startswith(prefix)}
    devices = {b["source"] for n in nodes.values() for b in n.get("devices", {}).values()}
    networks = {b["network"] for n in nodes.values() for b in n.get("devices", {}).values() if b.get("network")}
    tray = {"version": "0.6", "name": "dsx-gb300-tray-detail",
            "networks": {k: v for k, v in stack["networks"].items() if k in networks},
            "devices": {k: v for k, v in stack["devices"].items() if k in devices}, "vms": nodes}
    (ROOT / "tray.yaml").write_text(HEADER + "# Subset: SU1 / Rack1 / Tray1. Cable peers are in vm.yaml.\n" + yaml.safe_dump(tray, sort_keys=False))
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
