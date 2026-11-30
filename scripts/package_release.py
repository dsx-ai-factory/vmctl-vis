#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Build portable release ZIPs using only the Python standard library."""

import argparse
import hashlib
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]
PLATFORMS = (
    "linux-x64", "linux-arm64", "macos-x64", "macos-arm64",
    "windows-x64", "windows-arm64",
)
VERSION_PATTERN = r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z.-]+)?"
LEGAL_FILES = ("LICENSE", "NOTICE", "THIRD_PARTY_NOTICE")


def version():
    with (ROOT / "Cargo.toml").open("rb") as source:
        value = tomllib.load(source)["workspace"]["package"]["version"]
    if not re.fullmatch(VERSION_PATTERN, value):
        raise ValueError(f"Invalid release version: {value}")
    return value


def check_tag(tag):
    expected = f"v{version()}"
    if tag != expected:
        raise ValueError(f"Tag must match Cargo.toml: expected {expected}, got {tag}")


def archive_name(platform):
    return f"vmctl-vis-v{version()}-{platform}"


def copy_executable(source, destination):
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, destination)
    destination.chmod(0o755)


def legal_files(root):
    """Validate and enumerate the complete legal bundle relative to its root."""
    files = [root / name for name in LEGAL_FILES]
    licenses = root / "LICENSES"
    if licenses.is_symlink():
        raise ValueError(f"Release legal paths must not be symlinks: {licenses}")
    if not licenses.is_dir():
        raise ValueError(f"Missing required release license directory: {licenses}")
    inherited = []
    for path in sorted(licenses.rglob("*")):
        if path.is_symlink():
            raise ValueError(f"Release legal paths must not be symlinks: {path}")
        if not path.is_dir():
            inherited.append(path)
    if not inherited:
        raise ValueError(f"Release license directory contains no files: {licenses}")
    files.extend(inherited)
    for path in files:
        if path.is_symlink():
            raise ValueError(f"Release legal paths must not be symlinks: {path}")
        if not path.is_file():
            raise ValueError(f"Missing required release legal file: {path}")
        if path.stat().st_size == 0:
            raise ValueError(f"Empty required release legal file: {path}")
    return [path.relative_to(root) for path in files]


def build(platform, binaries, dist, output):
    if not (dist / "index.html").is_file() or not list(dist.glob("*.wasm")):
        raise ValueError(f"Missing browser build in {dist}; run trunk build --release")
    notices = legal_files(ROOT)
    output.mkdir(parents=True, exist_ok=True)
    name = archive_name(platform)
    suffix = ".exe" if platform.startswith("windows") else ""
    with tempfile.TemporaryDirectory() as directory:
        package = Path(directory) / name
        package.mkdir()
        for relative in notices:
            destination = package / relative
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / relative, destination)
        desktop = package / f"vmctl-vis{suffix}"
        if platform.startswith("macos"):
            app = package / "vmctl-vis.app"
            desktop = app / "Contents/MacOS/vmctl-vis"
            desktop.parent.mkdir(parents=True)
            with (app / "Contents/Info.plist").open("wb") as file:
                plistlib.dump({
                    "CFBundleName": "vmctl-vis",
                    "CFBundleDisplayName": "vmctl-vis",
                    "CFBundleExecutable": "vmctl-vis",
                    "CFBundleIdentifier": "com.nvidia.vmctl-vis",
                    "CFBundlePackageType": "APPL",
                    "CFBundleShortVersionString": version().split("-")[0],
                    "CFBundleVersion": version().split("-")[0],
                    "LSMinimumSystemVersion": "11.0",
                    "NSHighResolutionCapable": True,
                }, file)
        copy_executable(binaries / f"vmctl-vis{suffix}", desktop)
        copy_executable(binaries / f"vmctl-vis-server{suffix}",
                        package / f"vmctl-vis-server{suffix}")
        shutil.copytree(dist, package / "dist")
        shutil.copyfile(ROOT / "packaging/README.md", package / "README.md")
        if platform.startswith("windows"):
            shutil.copyfile(ROOT / "packaging/launch-web.cmd", package / "launch-web.cmd")
        else:
            extension = "command" if platform.startswith("macos") else "sh"
            copy_executable(ROOT / "packaging/launch-web.sh", package / f"launch-web.{extension}")
        if platform.startswith("macos"):
            # Ad-hoc signing makes the bundle structurally valid on Apple Silicon.
            # Developer ID signing/notarization requires separate Apple credentials.
            subprocess.run(["codesign", "--force", "--sign", "-", str(app)], check=True)
            subprocess.run(["codesign", "--verify", "--strict", str(app)], check=True)
        archive = output / f"{name}.zip"
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as file:
            for path in sorted(package.rglob("*")):
                if path.is_file():
                    file.write(path, path.relative_to(directory))
    return archive


def checksums(directory, platforms=PLATFORMS):
    expected = {f"{archive_name(platform)}.zip" for platform in platforms}
    actual = {p.name for p in directory.glob("*.zip")}
    if actual != expected:
        raise ValueError(f"Release assets differ: missing={expected - actual}, extra={actual - expected}")
    lines = []
    for name in sorted(expected):
        with (directory / name).open("rb") as file:
            digest = hashlib.file_digest(file, "sha256").hexdigest()
        lines.append(f"{digest}  {name}\n")
    manifest = directory / "SHA256SUMS"
    manifest.write_text("".join(lines), encoding="utf-8", newline="\n")
    return manifest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    package = commands.add_parser("build")
    package.add_argument("--platform", choices=PLATFORMS, required=True)
    package.add_argument("--binaries", type=Path, required=True)
    package.add_argument("--dist", type=Path, default=Path("dist"))
    package.add_argument("--output", type=Path, default=Path("artifacts/release"))
    commands.add_parser("check-tag").add_argument("tag")
    checksum = commands.add_parser("checksums")
    checksum.add_argument("directory", type=Path)
    checksum.add_argument("--platform", choices=PLATFORMS, action="append",
                          help="Require only these platforms; repeat for each target")
    args = parser.parse_args()
    if args.command == "check-tag":
        check_tag(args.tag)
    elif args.command == "checksums":
        print(checksums(args.directory, args.platform or PLATFORMS))
    else:
        print(build(args.platform, args.binaries, args.dist, args.output))


if __name__ == "__main__":
    main()
