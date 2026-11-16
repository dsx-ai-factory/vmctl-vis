#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT
"""Check first-party source headers without changing inherited license terms."""

import fnmatch
from pathlib import Path
import re
import sys
import tomllib

ROOT = Path(__file__).resolve().parent.parent
SUFFIXES = {
    ".go", ".rs", ".c", ".h", ".S", ".js", ".mjs", ".ts", ".css",
    ".html", ".sh", ".py", ".md", ".yaml", ".yml", ".toml", ".hcl",
    ".sql", ".service", ".timer", ".conf", ".network", ".in", ".ipxe",
    ".awk", ".jq", ".tla", ".Dockerfile", ".chroot", ".rules",
}
NAMES = {"Dockerfile", "Containerfile", "Justfile", "justfile", "Makefile", "source-workspace"}
EXCLUDED = {".git", ".state", ".work", "build", "node_modules", "target", "__pycache__"}
# These files retain inherited terms documented in vmctl-vis/NOTICE.
INHERITED = {
    "examples/_shared/base/authorize-key.sh",
    "examples/_shared/ubuntu/Image.pkr.hcl",
    "examples/_shared/ubuntu/first-boot.sh",
    "examples/_shared/ubuntu/provision.sh",
    "tests/fixtures/controllers.yaml",
    "tests/fixtures/large-topology.yaml",
}


def check(root):
    """Return paths missing a complete header or an explicit REUSE annotation."""
    annotations = []
    reuse = root / "REUSE.toml"
    if reuse.is_file():
        annotations = tomllib.loads(reuse.read_text())["annotations"]
    errors = []
    for path in sorted(root.rglob("*")):
        relative = path.relative_to(root)
        # Only the repository root build/ is generated; image build/ is source.
        if (path.is_symlink() or not path.is_file()
                or any(part in EXCLUDED - {"build"} for part in relative.parts)
                or relative.parts[0] in {"build", "deps", "compliance", "LICENSES"}):
            continue
        if path.suffix not in SUFFIXES and path.name not in NAMES:
            continue
        name = relative.as_posix()
        content = path.read_text()
        if name == "CONTRIBUTING.md" and content.strip() == "This project is currently not accepting contributions.":
            continue
        if any(a.get("SPDX-FileCopyrightText") and a.get("SPDX-License-Identifier") == "MIT"
               and any(fnmatch.fnmatchcase(name, pattern) for pattern in a["path"])
               for a in annotations):
            continue
        sidecar = Path(str(path) + ".license")
        header = "\n".join((sidecar.read_text() if sidecar.is_file() else content).splitlines()[:12])
        license_id = "Apache-2.0" if (root / "NOTICE").is_file() and name in INHERITED else "MIT"
        if (not re.search(r"SPDX-License-Identifier: " + re.escape(license_id) + r"(?:\s|$)", header)
                or not re.search(r"Copyright \(c\) \d{4}.*NVIDIA CORPORATION & AFFILIATES", header)):
            errors.append(name)
    return errors


def main():
    errors = check(ROOT)
    for name in errors:
        print(f"Missing or incomplete license header: {name}", file=sys.stderr)
    if errors:
        return 1
    print("License headers are complete.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
