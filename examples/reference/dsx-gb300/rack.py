#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Derive a readable host/DPU/BMC rack view from the complete reference.

The shared BlueField device and both power targets preserve each real compute
tray grouping. GPU/CPU/NVLink internals stay in Properties and the full model;
their omission here does not change the complete reference or its inventory.
"""
from collections import Counter
from copy import deepcopy
import hashlib
import json
from pathlib import Path

import yaml


ROOT = Path(__file__).resolve().parent
RACK = "s01-r01"


def main():
    source_bytes = (ROOT / "vm.yaml").read_bytes()
    inventory_bytes = (ROOT / "inventory.json").read_bytes()
    source = yaml.safe_load(source_bytes)
    inventory = json.loads(inventory_bytes)
    assets = inventory["assets"]
    trays = sorted(name for name, a in assets.items() if a["kind"] == "compute_tray" and a["rack"] == RACK)
    endpoints = {tray + suffix for tray in trays for suffix in ("-host", "-bf3", "-host-bmc", "-bf3-bmc")}
    switches = {link[side] for link in inventory["links"] for side, other in (("a", "b"), ("b", "a"))
                if link[other] in endpoints and link[side] not in endpoints}
    switches |= {name for name, a in assets.items() if a["kind"] == "rack_oob" and a["rack"] == RACK}
    selected = endpoints | switches
    links = [link for link in inventory["links"] if link["a"] in selected and link["b"] in selected]
    network_map = {link["id"]: link["id"] for link in links}
    for link in links:
        if link["fabric"] == "oob":
            endpoint = link["a"] if link["a"] in endpoints else link["b"]
            tray = assets[endpoint]["tray"]
            network_map[link["id"]] = f"oob-2x1g-{tray}"
    networks = set(network_map.values())
    shared_devices = {tray + "-bf3" for tray in trays}
    result = {"version": "0.6", "name": "dsx-gb300-s01-r01-dpu-groups", "networks": {}, "devices": {}, "vms": {}}
    retained_bindings = {}
    converted_bindings = {}

    for name in sorted(selected):
        node = deepcopy(source["vms"][name])
        original = node.pop("devices", {})
        node["nics"] = []
        keep, convert = {}, {}
        for key, binding in original.items():
            network = binding.get("network")
            if binding["source"] in shared_devices:
                assert not network or network in networks
                keep[key] = binding
            elif network in network_map:
                convert[key] = binding
        attached = set()
        for key, binding in convert.items():
            projected_network = network_map[binding["network"]]
            if projected_network not in attached:
                node["nics"].append({"network": projected_network})
                attached.add(projected_network)
            node.setdefault("env", {})[key.upper().replace("-", "_") + "_CABLE"] = {"value": binding["network"]}
        if keep:
            node["devices"] = keep
            for binding in keep.values():
                result["devices"][binding["source"]] = deepcopy(source["devices"][binding["source"]])
        if name in switches:
            # Complete source incidence remains data on the switch; upstream
            # core paths and other racks are outside this rack view.
            rates = Counter((link["fabric"], link["rate_gbps"])
                            for link in inventory["links"] if name in (link["a"], link["b"]))
            for (fabric, gbps), count in rates.items():
                node.setdefault("env", {})[f"LINKS_{fabric.upper()}_{gbps}G"] = {"value": str(count)}
            upstream = [link for link in inventory["links"] if name in (link["a"], link["b"])
                        and (link["a_port"] if link["a"] == name else link["b_port"]).startswith("uplink-")]
            if upstream:
                node["env"]["UPLINKS"] = {"value": str(len(upstream))}
                node["env"]["UPLINK_GBPS"] = {"value": str(upstream[0]["rate_gbps"])}
        if name.endswith("-host"):
            node["env"].update({
                "CONNECTX8_COUNT": {"value": "4"}, "CONNECTX8_PORT_GBPS": {"value": "800"},
                "BLUEFIELD3_COUNT": {"value": "1"}, "NVLINK_DOMAIN": {"value": RACK},
                "NVLINK_DOMAIN_GPUS": {"value": "72"}, "NVLINK_SWITCH_TRAYS": {"value": "9"},
                "NVLINK_SWITCH_CHIPS": {"value": "18"},
            })
        result["vms"][name] = node
        retained_bindings[name] = list(keep)
        converted_bindings[name] = list(convert)

    for name in sorted(networks):
        result["networks"][name] = deepcopy(source["networks"].get(name, {"name": name, "external": True}))

    # Check exact endpoint membership for every retained physical link.
    actual = {}
    for name, node in result["vms"].items():
        for net in [nic["network"] for nic in node["nics"]] + [b["network"] for b in node.get("devices", {}).values() if "network" in b]:
            actual.setdefault(net, set()).add(name)
    expected = {}
    for link in links:
        expected.setdefault(network_map[link["id"]], set()).update((link["a"], link["b"]))
    assert actual == expected
    assert set(actual) == networks
    assert len(trays) == 18 and len(switches) == 8 and len(links) == 144
    assert len(result["devices"]) == 18
    assert all("devices" not in result["vms"][name] for name in switches)
    assert Counter(link["fabric"] for link in links) == {"ib": 72, "eth": 36, "oob": 36}
    assert max(len(node["nics"]) for node in result["vms"].values()) <= 33
    for tray in trays:
        assert result["vms"][tray + "-host"]["devices"] == {"bf3": source["vms"][tray + "-host"]["devices"]["bf3"]}
        assert result["vms"][tray + "-bf3"]["devices"] == source["vms"][tray + "-bf3"]["devices"]
        for role in ("host", "bf3"):
            assert result["vms"][tray + "-" + role + "-bmc"]["power_target"] == tray + "-" + role

    header = """# Rack-level host / BlueField / BMC view derived from vm.yaml and inventory.json.
# SU 1, Rack 1: all 18 compute trays, four InfiniBand leaves, two Ethernet leaves,
# and two rack OOB switches. Ethernet and IB cables keep their original endpoint membership.
# Each tray's two separate 1G BMC cables are projected as one three-endpoint OOB segment;
# rack-inventory.json maps those 2x1G bundles to both original cables and physical endpoints.
# Each tray shares one BlueField device between its host and DPU, with separate BMC power targets.
# CPU/GPU/HCA/NVLink internals are summarized in Properties.
# Full topology and inventory retain component detail.
# Rack-wide NVLink edges are outside this view so the 18 host/DPU groups remain individually inspectable.
# Core uplinks and other rack endpoints remain in the full model and switch port-count properties.
# Reference cable assignments are generated, not observed vendor physical port numbers.
# Visualization only; reference.invalid images are non-executable placeholders.
# Source: https://docs.nvidia.com/pdf/dgx-spod-gb300-ra.pdf
"""
    (ROOT / "rack.yaml").write_text(header + yaml.safe_dump(result, sort_keys=False, width=120))
    report = {"rack": RACK, "source_sha256": hashlib.sha256(source_bytes).hexdigest(),
              "inventory_sha256": hashlib.sha256(inventory_bytes).hexdigest(),
              "compute_tray_groups": len(trays), "local_fabric_switches": len(switches),
              "links_by_fabric": dict(Counter(link["fabric"] for link in links)),
              "retained_links": [link["id"] for link in links],
              "network_projections": {name: [{"link": link["id"], "a": link["a"], "b": link["b"],
                                              "rate_gbps": link["rate_gbps"]} for link in links
                                             if network_map[link["id"]] == name] for name in sorted(networks)},
              "stack_resources": {key: len(result[key]) for key in ("vms", "devices", "networks")},
              "retained_device_bindings": retained_bindings, "bindings_projected_as_nics": converted_bindings,
              "checks": "passed"}
    (ROOT / "rack-inventory.json").write_text(json.dumps(report, indent=2) + "\n")
    # Small, fully connected detail for readable vector export.
    detail_endpoints = {tray + suffix for tray in trays[:2]
                        for suffix in ("-host", "-bf3", "-host-bmc", "-bf3-bmc")}
    detail_networks = {net for net, members in actual.items() if members & detail_endpoints}
    detail_nodes = set().union(*(actual[net] for net in detail_networks))
    detail = {"version": "0.6", "name": "dsx-gb300-two-tray-detail",
              "networks": {k: v for k, v in result["networks"].items() if k in detail_networks},
              "devices": {}, "vms": {}}
    for name in sorted(detail_nodes):
        node = deepcopy(result["vms"][name])
        node["nics"] = [nic for nic in node["nics"] if nic["network"] in detail_networks]
        for binding in node.get("devices", {}).values():
            detail["devices"][binding["source"]] = result["devices"][binding["source"]]
        detail["vms"][name] = node
    (ROOT / "dpu-detail.yaml").write_text(
        "# SU1 / Rack1 / Trays1-2. Derived subset of rack.yaml.\n" + header
        + yaml.safe_dump(detail, sort_keys=False, width=120))
    print(json.dumps({key: item for key, item in report.items() if key not in {
        "retained_links", "network_projections", "retained_device_bindings", "bindings_projected_as_nics"}}, indent=2))


if __name__ == "__main__":
    main()
