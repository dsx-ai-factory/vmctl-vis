#!/usr/bin/env python3
"""Extract a release ZIP and exercise its executables and bundled browser assets."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
import zipfile


def smoke(archive):
    # Spaces catch path quoting errors in launchers and distribution paths.
    with tempfile.TemporaryDirectory(prefix="vmctl release ") as directory:
        root = Path(directory)
        with zipfile.ZipFile(archive) as file:
            file.extractall(root)
            for entry in file.infolist():
                mode = entry.external_attr >> 16
                if mode:
                    (root / entry.filename).chmod(mode)
        package, = root.iterdir()
        windows = os.name == "nt"
        suffix = ".exe" if windows else ""
        desktop = package / f"vmctl-viz{suffix}"
        if (package / "vmctl-viz.app").exists():
            desktop = package / "vmctl-viz.app/Contents/MacOS/vmctl-viz"
        result = subprocess.run([str(desktop), "--version"], cwd=root,
                                check=True, capture_output=True, text=True, timeout=30)
        print(result.stdout.strip())
        for flag in ("--schema", "--dump"):
            result = subprocess.run([str(desktop), "--demo", flag], cwd=root,
                                    check=True, capture_output=True, text=True, timeout=30)
            assert json.loads(result.stdout), flag
        # Run the shipped launcher, with no vmctl on its configured path. Browsing
        # and editing must work even on a clean machine without a VM installation.
        if windows:
            command = ["cmd.exe", "/d", "/c", str(package / "launch-web.cmd")]
        else:
            extension = "command" if (package / "vmctl-viz.app").exists() else "sh"
            command = [str(package / f"launch-web.{extension}")]
        command += ["--listen", "127.0.0.1:0", "--vm-bin", "vmctl-viz-ci-missing-vm"]
        with tempfile.TemporaryFile(mode="w+") as log:
            child = subprocess.Popen(command, cwd=root, stdout=log, stderr=log)
            try:
                deadline = time.monotonic() + 30
                text = ""
                while time.monotonic() < deadline:
                    log.seek(0)
                    text = log.read()
                    match = re.search(r"http://127\.0\.0\.1:\d+", text)
                    if match:
                        url = match.group()
                        try:
                            with urllib.request.urlopen(url, timeout=2) as response:
                                html = response.read().decode()
                            break
                        except (OSError, urllib.error.URLError):
                            pass
                    if child.poll() is not None:
                        raise RuntimeError(f"Packaged server exited: {text}")
                    time.sleep(0.1)
                else:
                    raise RuntimeError(f"Packaged server did not start: {text}")
                assert 'id="vmctl-canvas"' in html
                assets = list((package / "dist").rglob("*.wasm"))
                assets += list((package / "dist").rglob("*.js"))
                assert assets
                for asset in assets:
                    path = asset.relative_to(package / "dist").as_posix()
                    with urllib.request.urlopen(f"{url}/{path}", timeout=10) as response:
                        assert response.read() == asset.read_bytes(), path
            finally:
                if windows:
                    subprocess.run(["taskkill", "/PID", str(child.pid), "/T", "/F"],
                                   check=False, capture_output=True)
                else:
                    child.terminate()
                try:
                    child.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait(timeout=5)
        print(f"ZIP smoke test passed: {archive.name}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    smoke(parser.parse_args().archive)
