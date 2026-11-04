#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Check editor field coverage against a vmctl checkout; no third-party modules.

This catches added/removed wire fields. Custom YAML union behavior and semantic
rules still need review and the Rust round-trip/integration tests.
"""
import argparse
import json
from pathlib import Path
import re
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("vmctl", type=Path, help="path to the upstream vmctl checkout")
parser.add_argument("--binary", type=Path, default=Path("target/debug/vmctl-viz"))
args = parser.parse_args()
schema = json.loads(subprocess.check_output([str(args.binary.resolve()), "--schema"]))
source = "\n".join((args.vmctl / file).read_text() for file in (
    "internal/stack/config.go", "internal/stack/devices.go", "internal/domain/probe.go"
))

def rust_fields(value):
    if "$ref" in value:
        value = schema["$defs"][value["$ref"].rsplit("/", 1)[1]]
    fields = set(value.get("properties", {}))
    for branch in value.get("anyOf", value.get("oneOf", [])):
        fields |= rust_fields(branch)
    return fields

mapping = {
    "Config": "StackConfig", "ImageConfig": "ImageConfig",
    "VMImageBuildConfig": "ImageBuild", "vmImageObject": "BuiltImage",
    "NetworkConfig": "NetworkConfig", "NetworkLinkConfig": "NetworkLink",
    "NetworkOptionsConfig": "NetworkOptions", "VolumeConfig": "VolumeConfig",
    "VMVolumeConfig": "VolumeBinding", "VMConfig": "VmConfig",
    "SMBIOSConfig": "Smbios", "PortPublicationConfig": "Publication",
    "NICConfig": "Nic", "EnvValue": "EnvValue", "EnvValueSource": "EnvSource",
    "FirmwareImageConfig": "FirmwareImage", "DeviceConfig": "DeviceConfig",
    "VMDeviceConfig": "DeviceBinding", "ProbeSpec": "ProbeSpec",
}
errors = []
count = 0
for go, rust in mapping.items():
    match = re.search(r"type\s+" + go + r"\s+struct\s*\{(.*?)\n\}", source, re.S)
    if not match:
        errors.append(f"Upstream struct disappeared: {go}")
        continue
    expected = {tag.split(",")[0] for tag in re.findall(r'yaml:"([^\"]+)"', match[1])}
    expected.discard("-")
    if go == "VMConfig":
        expected |= {"image", "firmware"}  # custom MarshalYAML wire fields
    actual = rust_fields(schema if rust == "StackConfig" else schema["$defs"][rust])
    if expected != actual:
        errors.append(f"{go}/{rust}: missing={sorted(expected-actual)}, extra={sorted(actual-expected)}")
    count += len(expected)
# ProbeConfig's Go wrapper has no wire fields: config_yaml.go marshals these.
if rust_fields(schema["$defs"]["ProbeConfig"]) != {"version", "readiness", "health"}:
    errors.append("ProbeConfig custom wire shape changed")
if errors:
    raise SystemExit("\n".join(errors))
print(f"Schema coverage matches {len(mapping)} Go structs and {count} fields, plus the custom probe mapping.")
