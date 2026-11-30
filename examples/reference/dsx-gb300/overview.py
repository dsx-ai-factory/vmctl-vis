#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Derive a rack-level visualization without changing the complete reference.

Each physical link remains accounted for by a bundle of equal-speed links
between the same aggregated endpoints. The assignments remain generated
logical reference assignments, not an as-built cabling plan.
"""
from collections import Counter, defaultdict
from copy import deepcopy
import hashlib
import json
from pathlib import Path

import yaml


ROOT = Path(__file__).resolve().parent
SWITCH_KINDS = {
    "ib_leaf", "ib_spine", "ethernet_compute_leaf", "ethernet_spine",
    "hps_leaf", "mgmt_leaf", "oob_aggregation", "rack_oob",
}


def main():
    inventory_bytes = (ROOT / "inventory.json").read_bytes()
    source_bytes = (ROOT / "vm.yaml").read_bytes()
    inventory = json.loads(inventory_bytes)
    source = yaml.safe_load(source_bytes)
    assets = inventory["assets"]
    racks = {name for name, facts in assets.items() if facts["kind"] == "rack"}
    switches = {name for name, facts in assets.items() if facts["kind"] in SWITCH_KINDS}
    roles = set(inventory["service_roles"])
    result = {"version": "0.6", "name": "dsx-gb300-2su-overview", "networks": {}, "devices": {}, "vms": {}}
    rack_counts = {rack: Counter(a["kind"] for a in assets.values() if a.get("rack") == rack) for rack in racks}

    def value(text):
        return {"value": str(text)}

    def retain(name):
        node = deepcopy(source["vms"][name])
        node.pop("devices", None)
        node.pop("power_target", None)
        result["vms"][name] = node
        for nic in node.get("nics", []):
            result["networks"][nic["network"]] = deepcopy(source["networks"][nic["network"]])

    for name in sorted(switches | roles):
        retain(name)
    for rack in sorted(racks):
        counts = rack_counts[rack]
        facts = {
            "SCALABLE_UNIT": assets[rack]["su"],
            "COMPUTE_TRAYS": counts["compute_tray"],
            "B300_GPUS": counts["gpu"],
            "GRACE_CPUS": counts["grace_cpu"],
            "BLUEFIELD3_DPUS": counts["bluefield3"],
            "CONNECTX8_HCAS": counts["connectx8"],
            "NVLINK_SWITCH_TRAYS": counts["nvlink_switch_tray"],
            "NVLINK_SWITCH_CHIPS": counts["nvlink_switch_chip"],
            "POWER_SHELVES": counts["power_shelf"],
            "PSUS": counts["psu"],
            "NVME_DRIVES": counts["nvme"],
        }
        result["vms"][rack] = {
            "image": "reference.invalid/dsx/gb300-nvl72-rack:reference",
            "arch": "aarch64", "nics": [], "allow_egress": False, "wait_ready": False,
            "env": {key: value(item) for key, item in facts.items()},
            "devices": {"nvlink": {"source": rack + "-nvlink", "port": "rack"}},
        }
        result["devices"][rack + "-nvlink"] = {
            "image": "reference.invalid/dsx/nvlink5-domain:reference",
            "parameters": {"gpus": str(counts["gpu"]),
                           "switch_trays": str(counts["nvlink_switch_tray"]),
                           "switch_chips": str(counts["nvlink_switch_chip"]),
                           "gpu_links": str(sum(link["links"] for link in inventory["nvlink_links"]
                                                if assets[link["gpu"]]["rack"] == rack))},
        }

    def aggregate(name):
        if name in result["vms"]:
            return name
        # Host VM names are the only endpoints without a direct inventory asset.
        candidate = name.removesuffix("-host")
        facts = assets.get(name, assets.get(candidate))
        assert facts and facts.get("rack") in racks, name
        return facts["rack"]

    bundles = defaultdict(list)
    for link in inventory["links"]:
        a, b = sorted((aggregate(link["a"]), aggregate(link["b"])))
        assert a != b, link
        bundles[(link["fabric"], link["rate_gbps"], a, b)].append(link["id"])
    bundle_report = []
    for index, ((fabric, gbps, a, b), links) in enumerate(sorted(bundles.items()), 1):
        count = len(links)
        name = f"{fabric}-{count}x{gbps}g-{index:03}"
        result["networks"][name] = {"name": name, "external": True}
        for node, peer in ((a, b), (b, a)):
            result["vms"][node]["nics"].append({"network": name})
            key = ("LINK_" + fabric + "_" + peer).upper().replace("-", "_")
            result["vms"][node].setdefault("env", {})[key] = value(f"{count}x{gbps}G")
        bundle_report.append({"network": name, "fabric": fabric, "rate_gbps": gbps,
                              "a": a, "b": b, "count": count, "source_links": links})

    incidence = Counter()
    for bundle in bundle_report:
        incidence[bundle["fabric"]] += bundle["count"]
    assert incidence == Counter(link["fabric"] for link in inventory["links"])
    assert sum(bundle["count"] for bundle in bundle_report) == len(inventory["links"])
    assert len(result["vms"]) == len(racks) + len(switches) + len(roles)
    assert max(len(node["nics"]) for node in result["vms"].values()) <= 33
    for rack in racks:
        assert rack_counts[rack]["compute_tray"] == 18
        assert rack_counts[rack]["gpu"] == 72
        oob = {b["b"] if b["a"] == rack else b["a"]: b["count"]
               for b in bundle_report if b["fabric"] == "oob" and rack in (b["a"], b["b"])}
        assert oob == {rack + "-oob1": 36, rack + "-oob2": 35}, (rack, oob)

    header = """# Aggregated visualization of vm.yaml, generated by overview.py.
# One VM represents each complete 18-tray GB300 NVL72 rack.
# Every fabric switch and logical service role remains individually represented.
# Network labels count same-speed physical reference links between aggregate endpoints.
# Rack OOB bundles include host/BF3 BMCs, NVSwitch management, and power-shelf BMCs.
# Rack-local NVLink is a device projection, not Ethernet or an inter-rack fabric.
# Reference cable assignments are generated, not observed or vendor physical port numbers.
# Non-deployable placeholders; see inventory.json and README.md for provenance and scope.
# Source: https://docs.nvidia.com/pdf/dgx-spod-gb300-ra.pdf
"""
    (ROOT / "overview.yaml").write_text(header + yaml.safe_dump(result, sort_keys=False, width=120))
    report = {"source_sha256": hashlib.sha256(source_bytes).hexdigest(),
              "inventory_sha256": hashlib.sha256(inventory_bytes).hexdigest(),
              "racks": len(racks), "switches": len(switches), "logical_service_roles": len(roles),
              "stack_resources": {key: len(result[key]) for key in ("vms", "devices", "networks")},
              "physical_links": len(inventory["links"]), "bundles": len(bundle_report),
              "links_by_fabric": dict(incidence),
              "max_vm_nics": max(len(node["nics"]) for node in result["vms"].values()),
              "checks": "passed", "bundle_links": bundle_report}
    (ROOT / "overview-inventory.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({key: item for key, item in report.items() if key != "bundle_links"}, indent=2))


if __name__ == "__main__":
    main()
