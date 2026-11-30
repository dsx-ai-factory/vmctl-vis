#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Validate lessons, or run their acceptance checks using vmctl's default catalog."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import uuid

ROOT = Path(__file__).resolve().parent


def cleanup_stack(vm, env, stack, log):
    command = vm + ["stack", "down", stack, "--force", "--volumes"]
    result = subprocess.run(command, env=env, stdout=log, stderr=subprocess.STDOUT, timeout=120)
    if result.returncode == 0:
        return
    # Some vmctl versions retry a failed pending start before normal teardown.
    # Kill cancels that intent. Only act on inventory owned by this exact stack.
    inventory = json.loads(subprocess.check_output(vm + ["ps", "--format", "json"], env=env, text=True, timeout=30))
    for machine in inventory["machines"]:
        if machine.get("stack") == stack:
            subprocess.run(vm + ["kill", machine["id"]], check=True, env=env, stdout=log, stderr=subprocess.STDOUT, timeout=60)
    subprocess.run(command, check=True, env=env, stdout=log, stderr=subprocess.STDOUT, timeout=120)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("lessons", nargs="*", help="Lesson numbers, e.g. 00 01 09; default: all")
    parser.add_argument("--live", action="store_true", help="Boot, verify, and remove each selected lab")
    parser.add_argument("--logs", type=Path, default=ROOT.parent / "artifacts/tutorial-check")
    args = parser.parse_args()
    available = {p.name[:2]: p for p in sorted(ROOT.glob("[0-9][0-9]-*")) if (p / "vm.yaml").is_file()}
    selected = args.lessons or list(available)
    if any(n not in available for n in selected):
        parser.error("Unknown lesson. Available: " + ", ".join(available))
    env = os.environ.copy()
    vm = ["vm"]
    for number in selected:
        subprocess.run(vm + ["stack", "validate", "-f", str(available[number] / "vm.yaml")], check=True, env=env)
    for script in ROOT.rglob("*.sh"):
        subprocess.run(["bash", "-n", str(script)], check=True)
    for script in ROOT.rglob("*.py"):
        compile(script.read_bytes(), str(script), "exec")
    print(f"Validated {len(selected)} manifests and tutorial script syntax.", flush=True)
    if not args.live:
        return
    # Refuse to take over an existing tutorial, even in a shared catalog.
    listing = subprocess.check_output(vm + ["stack", "list"], text=True, env=env)
    existing = {line.split()[0] for line in listing.splitlines() if line.split()}
    collisions = existing.intersection("tutorial-" + number for number in selected)
    if collisions:
        parser.error("Live checks require unused stack names: " + ", ".join(sorted(collisions)))
    args.logs.mkdir(parents=True, exist_ok=True)
    for number in selected:
        lesson = available[number]
        stack = "tutorial-" + number
        log_path = args.logs / (lesson.name + ".log")
        started = time.monotonic()
        print(f"Running {lesson.name}; log: {log_path}", flush=True)
        with log_path.open("w") as log:
            def run(command, **kwargs):
                return subprocess.run(command, check=True, env=env, stdout=log, stderr=subprocess.STDOUT, timeout=1800, **kwargs)

            try:
                run([str(lesson / "run.sh")])
                # All persistent configurations must also survive a cold restart.
                run(vm + ["stack", "stop", "-f", str(lesson / "vm.yaml")])
                run(vm + ["stack", "up", "-f", str(lesson / "vm.yaml")])
                run([str(lesson / "verify.sh")])
                if number in ("08", "09"):
                    machine = stack + ("-files" if number == "08" else "-database")
                    marker = uuid.uuid4().hex
                    run(vm + ["shell", machine, "--", "sudo", "python3", "-c",
                              "import os; from pathlib import Path; "
                              f"Path('/srv/data/retained.txt').write_text('{marker}\\n'); os.sync()"])
                    # Retention is not a claim of crash consistency. Shut down
                    # gracefully before deleting root disks and retaining data.
                    run(vm + ["stack", "stop", "-f", str(lesson / "vm.yaml")])
                    run(vm + ["stack", "down", stack, "--force"])
                    run([str(lesson / "run.sh")])
                    actual = subprocess.check_output(vm + ["shell", machine, "--", "sudo", "cat", "/srv/data/retained.txt"], env=env, text=True, timeout=30)
                    if actual.strip() != marker:
                        raise RuntimeError("Named volume lost its marker during stack recreation")
                    log.write("Named-volume destroy/recreate check: PASS\n")
            finally:
                # This also runs after failures, Ctrl+C, and timeouts.
                cleanup_stack(vm, env, stack, log)
        print(f"{lesson.name}: PASS ({time.monotonic() - started:.1f}s, including cleanup)", flush=True)


if __name__ == "__main__":
    try:
        main()
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired, RuntimeError) as error:
        print(f"Tutorial check failed: {error}", file=sys.stderr)
        sys.exit(1)
