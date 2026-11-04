#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT
"""Generate the source-release dependency inventory from locked Cargo metadata.

This is a conservative, all-target, all-feature inventory, not a binary SBOM or
an OSRB approval. Cargo downloads are classified as customer-fetched components.
All discovered notice texts are retained; no alternative license is selected.
"""

import argparse
import collections
import csv
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess
import sys
import tomllib
from urllib.parse import quote

ROOT = Path(__file__).resolve().parents[1]
HEADERS = [
    "Package / Component Name", "Version", "License",
    "Link to Component's License", "Method of Distribution",
    "Method of Inclusion", "Usage Method with NV proprietary code", "Comments",
    "Location where component was downloaded from",
    "Link to internal IT Controlled Repository",
]
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
LICENSE_NAME = re.compile(r"(?:^|[-_.])(licen[cs]e|copying|copyright|notice|authors)(?:[-_.]|$)", re.I)
LICENSE_DIRS = {"license", "licenses", "licence", "licences"}
CODE_SUFFIXES = {".rs", ".c", ".h", ".cc", ".cpp", ".py", ".js", ".go", ".a", ".def"}
SCOPE = "All Cargo.lock packages; all workspace features and targets; source release only"


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def package_key(package):
    return package["name"], package["version"], package.get("source")


def relative_file(root, name):
    path = (root / name).resolve()
    if not path.is_relative_to(root.resolve()):
        raise ValueError(f"License path escapes its source directory: {name}")
    if not path.is_file():
        raise ValueError(f"Required license file is missing: {name}")
    return path


def notice_files(package):
    root = Path(package["manifest_path"]).parent.resolve()
    result = set()
    if package.get("license_file"):
        result.add(relative_file(root, package["license_file"]))
    for path in root.rglob("*"):
        if not path.is_file() or path.suffix.lower() in CODE_SUFFIXES:
            continue
        relative = path.relative_to(root)
        # The bundled fonts use OFL.txt, UFL.txt and Hack-Regular.txt, in
        # addition to filenames containing "license". Preserve those too.
        font_notice = path.suffix.lower() == ".txt" and path.with_suffix(".ttf").is_file()
        if (LICENSE_NAME.search(path.name)
                or path.name.lower() in {"ofl.txt", "ufl.txt"}
                or any(part.lower() in LICENSE_DIRS for part in relative.parts[:-1])
                or font_notice):
            result.add(relative_file(root, relative))
    return sorted(result, key=lambda path: path.relative_to(root).as_posix())


def dependency_edges(metadata):
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    incoming = collections.defaultdict(list)
    for node in nodes.values():
        parent = packages[node["id"]]
        for dependency in node["deps"]:
            for kind in dependency["dep_kinds"]:
                incoming[dependency["pkg"]].append({
                    "from": f"{parent['name']}@{parent['version']}",
                    "workspace": node["id"] in metadata["workspace_members"],
                    "kind": kind["kind"] or "normal",
                    "target": kind["target"],
                })
    scopes = collections.defaultdict(set)
    pending = [(member, "normal") for member in metadata["workspace_members"]]
    seen = set()
    while pending:
        node_id, scope = pending.pop()
        if (node_id, scope) in seen:
            continue
        seen.add((node_id, scope))
        scopes[node_id].add(scope)
        for dependency in nodes[node_id]["deps"]:
            for kind in dependency["dep_kinds"]:
                # Once under a dev/build dependency, its ordinary dependencies
                # serve that same purpose. Preserve multiple possible usages.
                child_scope = scope if scope != "normal" else kind["kind"] or "normal"
                if child_scope == "normal" and any("proc-macro" in target["kind"] for target in packages[dependency["pkg"]]["targets"]):
                    child_scope = "build"
                pending.append((dependency["pkg"], child_scope))
    return incoming, scopes


def generate(root, metadata, supplements=None, references=None):
    lock_bytes = (root / "Cargo.lock").read_bytes()
    locked = {package_key(package): package for package in tomllib.loads(lock_bytes.decode())["package"]}
    external = [package for package in metadata["packages"] if package["source"]]
    expected = {key for key in locked if key[2]}
    actual = {package_key(package) for package in external}
    if actual != expected:
        raise ValueError(f"Metadata differs from Cargo.lock: missing={sorted(expected - actual)}, extra={sorted(actual - expected)}")
    incoming, scopes = dependency_edges(metadata)
    supplements = supplements or {}
    unknown = set(supplements) - {f"{package['name']}@{package['version']}" for package in external}
    if unknown:
        raise ValueError(f"License supplements refer to unlocked packages: {sorted(unknown)}")
    records = []
    texts = {}
    text_origins = collections.defaultdict(list)
    references = references or {}
    for identifier, reference in sorted(references.items()):
        data = relative_file(root, reference["path"]).read_bytes()
        digest = sha256(data)
        if digest != reference["sha256"]:
            raise ValueError(f"License reference checksum mismatch: {identifier}")
        texts[digest] = data.decode("utf-8")
        text_origins[digest].append(f"SPDX standard license text reference {identifier}: {reference['url']}")
    for package in sorted(external, key=package_key):
        key = package_key(package)
        identity = f"{package['name']}@{package['version']}"
        if package["source"] != REGISTRY:
            raise ValueError(f"Unsupported dependency source for {identity}: {package['source']}")
        checksum = locked[key].get("checksum", "")
        if not re.fullmatch(r"[0-9a-f]{64}", checksum):
            raise ValueError(f"Missing or invalid Cargo.lock checksum for {identity}")
        if not package.get("license") and not package.get("license_file"):
            raise ValueError(f"Missing license metadata for {identity}")
        crate_root = Path(package["manifest_path"]).parent.resolve()
        vcs = crate_root / ".cargo_vcs_info.json"
        source_revision = None
        if vcs.is_file():
            source_revision = json.loads(vcs.read_text())["git"]["sha1"]
        encoded_name, encoded_version = quote(package["name"], safe=""), quote(package["version"], safe="")
        docs_base = f"https://docs.rs/crate/{encoded_name}/{encoded_version}/source/"
        files = []
        for path in notice_files(package):
            data = path.read_bytes()
            text = data.decode("utf-8")
            relative = path.relative_to(crate_root).as_posix()
            digest = sha256(data)
            files.append({"path": relative, "sha256": digest, "url": docs_base + quote(relative), "origin": "crate"})
            texts[digest] = text
            text_origins[digest].append(f"{identity}: {relative}")
        for supplement in supplements.get(identity, []):
            path = relative_file(root, supplement["path"])
            data = path.read_bytes()
            digest = sha256(data)
            if digest != supplement["sha256"]:
                raise ValueError(f"License supplement checksum mismatch for {identity}: {supplement['path']}")
            if source_revision and supplement.get("source_revision") != source_revision:
                raise ValueError(f"License supplement revision differs from crate source for {identity}")
            files.append({**supplement, "origin": "pinned-upstream"})
            texts[digest] = data.decode("utf-8")
            text_origins[digest].append(f"{identity}: {supplement['url']}")
        records.append({
            "name": package["name"], "version": package["version"],
            "purl": f"pkg:cargo/{encoded_name}@{encoded_version}",
            "source": package["source"], "crate_sha256": checksum,
            "download_url": f"https://static.crates.io/crates/{encoded_name}/{encoded_name}-{encoded_version}.crate",
            "repository": package.get("repository"), "source_revision": source_revision,
            "authors": package.get("authors", []),
            "license_expression": package.get("license"),
            "declared_license_file": relative_file(crate_root, package["license_file"]).relative_to(crate_root).as_posix() if package.get("license_file") else None,
            "license_url": docs_base + "Cargo.toml",
            "notice_files": files,
            "notice_status": "texts-collected-review-pending" if files else "missing-license-text",
            "usage_scopes": sorted(scopes[package["id"]]),
            "dependency_edges": sorted(incoming[package["id"]], key=lambda edge: (edge["from"], edge["kind"], edge["target"] or "")),
            "cargo_target_kinds": sorted({kind for target in package["targets"] for kind in target["kind"]}),
            "features": sorted(next(node["features"] for node in metadata["resolve"]["nodes"] if node["id"] == package["id"])),
        })
    document = {
        "format_version": 1, "scope": SCOPE,
        "cargo_lock_sha256": sha256(lock_bytes),
        "metadata_command": "cargo metadata --locked --all-features --format-version 1",
        "distribution": "Source only; Cargo dependencies are fetched by the customer, not vendored",
        "review_status": "Pending OSRB review; collected texts do not select licenses or establish approval",
        "scope_notes": "Usage scopes are a conservative transitive union. Target predicates belong to individual edges and are not evaluated for a specific build. Proc-macro and custom-build target kinds identify compiler-side code.",
        "license_reference_texts": references,
        "packages": records,
    }
    csv_buffer = io.StringIO(newline="")
    writer = csv.writer(csv_buffer, lineterminator="\n")
    writer.writerow(HEADERS)
    for record in records:
        compiler_only = not set(record["cargo_target_kinds"]) - {"proc-macro", "custom-build"}
        usage = "Customer build/test dependency" if compiler_only or "normal" not in record["usage_scopes"] else "Customer compiles dependency when building source"
        writer.writerow([
            record["name"], record["version"], record["license_expression"] or "See declared license file",
            "; ".join(file["url"] for file in record["notice_files"]) or record["license_url"],
            "Component downloaded by customer from non-Nvidia location",
            "Cargo dependency; not vendored in source release", usage,
            f"All targets/features; scopes={','.join(record['usage_scopes'])}; {record['notice_status']}; OSRB review pending. No license alternative selected.",
            record["download_url"], "Pending owner confirmation",
        ])
    notices = [
        "vmctl-vis source-release dependency notices\n",
        f"Scope: {SCOPE}\nCargo.lock SHA-256: {sha256(lock_bytes)}\n",
        "These dependencies are downloaded by the customer; they are not vendored in the source release.\n",
        "Texts below are copied from locked crate sources and any explicitly pinned upstream supplements.\n",
        "Collection is not an OSRB approval or a selection among alternative licenses.\n",
        "Missing texts and additional embedded-asset obligations require review.\n\n",
        "Standard SPDX license texts are included as references. Their template placeholders do not replace upstream copyright notices or resolve missing upstream grants.\n\n",
    ]
    for record in records:
        notices.append(f"{record['name']} {record['version']}\nDeclared license: {record['license_expression']}\nStatus: {record['notice_status']}\n")
        for file in record["notice_files"]:
            notices.append(f"  {file['path']} — SHA-256 {file['sha256']}\n  {file['url']}\n")
        notices.append("\n")
    for digest, text in sorted(texts.items()):
        notices.append(f"{'=' * 78}\nLicense/notice text SHA-256: {digest}\n")
        notices.extend(origin + "\n" for origin in sorted(text_origins[digest]))
        notices.append("\n" + text + ("" if text.endswith("\n") else "\n") + "\n")
    return {
        "dependencies.json": json.dumps(document, ensure_ascii=False, indent=2) + "\n",
        "dependencies.csv": csv_buffer.getvalue(),
        "dependency-notices.txt": "".join(notices),
    }, [f"{record['name']}@{record['version']}" for record in records if record["notice_status"] == "missing-license-text"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--metadata", type=Path, help="Previously generated all-features Cargo metadata JSON")
    parser.add_argument("--output", type=Path, default=ROOT / "compliance")
    parser.add_argument("--notices", type=Path, default=ROOT / "THIRD_PARTY_NOTICE")
    parser.add_argument("--supplements", type=Path, default=ROOT / "compliance/license-supplements.json", help="Pinned upstream license supplement manifest")
    parser.add_argument("--license-references", type=Path, default=ROOT / "compliance/license-reference-texts.json")
    parser.add_argument("--check", action="store_true", help="Fail if generated files differ from checked-in outputs")
    parser.add_argument("--strict", action="store_true", help="Also fail if a package has no collected license text")
    args = parser.parse_args()
    try:
        if args.metadata:
            metadata = json.loads(args.metadata.read_text())
        else:
            result = subprocess.run(["cargo", "metadata", "--locked", "--all-features", "--format-version", "1"], cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True)
            metadata = json.loads(result.stdout)
        supplements = json.loads(args.supplements.read_text()) if args.supplements else None
        references = json.loads(args.license_references.read_text()) if args.license_references else None
        outputs, missing = generate(ROOT, metadata, supplements, references)
        destinations = {name: args.notices if name == "dependency-notices.txt" else args.output / name for name in outputs}
        if args.check:
            stale = [name for name, content in outputs.items() if not destinations[name].is_file() or destinations[name].read_bytes() != content.encode("utf-8")]
            if stale:
                raise ValueError(f"Dependency inventory is stale: {', '.join(stale)}; regenerate with scripts/dependency_inventory.py")
        else:
            args.output.mkdir(parents=True, exist_ok=True)
            for name, content in outputs.items():
                destinations[name].write_text(content, encoding="utf-8", newline="\n")
        print(f"Dependency inventory: {len(metadata['packages']) - len(metadata['workspace_members'])} external packages; {len(missing)} need upstream license texts")
        if missing:
            print("Missing license texts: " + ", ".join(missing), file=sys.stderr)
            if args.strict:
                return 1
        return 0
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        print(f"Cannot generate dependency inventory: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
