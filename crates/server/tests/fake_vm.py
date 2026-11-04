#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Controlled vmctl process fixture; state and commands stay beside this file."""
import json
import os
import sys
import time
from pathlib import Path

root = Path(__file__).parent
args = sys.argv[1:]
with (root / "invocations").open("a") as out:
    out.write(json.dumps(args) + "\n")
source = (root / "manifest").read_text()
state = (root / "state").read_text().strip()
if len(args) == 4 and args[:3] == ["stack", "validate", "-f"] and (args[3] == source or (Path(args[3]).parent == root and Path(args[3]).name.startswith(".vmctl-vis-apply-"))):
    (root / "validation-started").touch()
    if (root / "validation-delay").exists():
        time.sleep(float((root / "validation-delay").read_text()))
    if (root / "invalid").exists():
        print("fixture validation failed", file=sys.stderr)
        sys.exit(2)
    print(f"{source} is valid")
elif args == ["image", "layers", "--", "fixture/app:latest"]:
    print("sha256:" + "a" * 64)
elif args == ["stack", "list"]:
    print(f"{'NAME':<10}{'MANIFEST':<150}{'STATUS':<12}{'VMS':<6}{'NETWORKS':<12}VOLUMES")
    if state != "absent":
        print(f"{'lab':<10}{source:<150}{'current':<12}{1:<6}{1:<12}1")
elif args == ["stack", "inspect", "lab"]:
    print("NAME       lab\nNETWORKS   lan")
elif args == ["ps", "--format", "json"]:
    machines = [] if state == "absent" else [
        {"id": "fixture-app-id", "name": "app", "stack": "lab", "state": state, "image": "fixture/app:latest",
         "cpus": 2, "memory_mib": 2048, "env": {"TOKEN": "private-secret"}}]
    if (root / "worker-state").exists():
        worker_state = (root / "worker-state").read_text().strip()
        if worker_state != "absent":
            machines.append({"id": "fixture-worker-id", "name": "worker", "stack": "lab", "state": worker_state, "image": "fixture/app:latest"})
    if (root / "capture-metadata.json").exists():
        metadata = json.loads((root / "capture-metadata.json").read_text())
        for machine in machines:
            machine.update(metadata.get(machine["name"], {}))
            for nic in machine.get("runtime", {}).get("nics", []):
                if nic.get("namespace_pid") == "backend":
                    nic["namespace_pid"] = os.getppid()
    print(json.dumps({"machines": machines}))
elif args == ["device", "list"]:
    print(json.dumps([] if state == "absent" else [
        {"name": "lab/chip", "stack": "lab", "phase": "ready", "image": "fixture/chip:latest"}]))
elif args == ["volume", "ls", "--format", "json"]:
    print(json.dumps([{"name": "lab/data", "stack": "lab", "phase": "ready", "size_bytes": 1073741824}]))
elif args == ["network", "list"]:
    print("ID  NAME  BRIDGE  MTU   EXPORT  RUNTIME  HOST IFACE  MAC")
    if state != "absent":
        print("123 lan br-lan 1500 - - - -")
        if (root / "capture-metadata.json").exists():
            print("456 fabric br-fabric 1500 - - - -")
elif len(args) >= 2 and args[:1] == ["stack"] and args[1] in ("up", "stop", "down"):
    with (root / "actions").open("a") as out:
        out.write(json.dumps(args) + "\n")
    print("begin " + args[1], flush=True)
    if (root / "ignore-term").exists():
        import signal
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
    (root / "action-pid").write_text(str(os.getpid()))
    if (root / "hang").exists():
        time.sleep(30)
    time.sleep(0.25)
    if (root / "fail").exists() and (root / "fail").read_text() == args[1]:
        print("fixture " + args[1] + " failed", file=sys.stderr)
        sys.exit(1)
    (root / "state").write_text({"up": "running", "stop": "stopped", "down": "absent"}[args[1]])
    if (root / "worker-state").exists():
        (root / "worker-state").write_text({"up": "running", "stop": "stopped", "down": "absent"}[args[1]])
    if args[1] == "up" and (root / "apply-metadata.json").exists():
        (root / "capture-metadata.json").write_text((root / "apply-metadata.json").read_text())
    print("finished " + args[1], flush=True)
elif len(args) == 2 and args[0] in ("start", "stop") and args[1] == "fixture-app-id":
    with (root / "actions").open("a") as out:
        out.write(json.dumps(args) + "\n")
    (root / "state").write_text("running" if args[0] == "start" else "stopped")
    print("finished " + args[0], flush=True)
elif len(args) == 2 and args[0] == "shell" and args[1] in ("fixture-app-id", "fixture-worker-id"):
    import os
    import tty
    assert os.isatty(0), "shell requires a PTY"
    (root / "shell-pid").write_text(str(os.getpid()))
    tty.setraw(0)
    os.write(1, b"\x1b[32mFixture shell ready\x1b[0m\r\n$ ")
    line = bytearray()
    while True:
        char = os.read(0, 1)
        if not char:
            break
        if char == b"\x03":
            line.clear()
            os.write(1, b"^C\r\n$ ")
        elif char in (b"\r", b"\n"):
            command = line.decode(errors="replace")
            line.clear()
            if command == "exit":
                break
            if command.startswith("exit "):
                code = int(command.split()[1])
                os.write(1, f"fixture exit {code}\r\n".encode())
                sys.exit(code)
            if command == "size":
                cols, rows = os.get_terminal_size(0)
                command = f"size={rows}x{cols}"
            os.write(1, ("fixture:" + command + "\r\n$ ").encode())
        else:
            line.extend(char)
else:
    print("unexpected arguments: " + repr(args), file=sys.stderr)
    sys.exit(2)
