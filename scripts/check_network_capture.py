#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Check real packet collection with plain and VXLAN curl in isolated Linux
namespaces. No VMs or host interfaces are modified. Requires unshare, ip,
nsenter, curl, and a built target/debug/vmctl-viz-server.
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from urllib.request import Request, urlopen

from backend_connection import parse_launcher, auth_headers

ROOT = Path(__file__).resolve().parents[1]
if "--inside" not in sys.argv:
    subprocess.run(["unshare", "--user", "--map-root-user", "--net", "--", sys.executable, __file__, "--inside", *sys.argv[1:]], check=True)
    sys.exit(0)

def run(*args):
    subprocess.run(args, check=True, stdout=subprocess.DEVNULL)

def net(pid, *args):
    run("nsenter", "--target", str(pid), "--net", "--", *args)

processes = []
try:
    run("ip", "link", "set", "lo", "up")
    run("ip", "link", "add", "br-lan", "type", "bridge")
    run("ip", "link", "set", "br-lan", "up")
    peers = []
    for number in (1, 2):
        peer = subprocess.Popen(["unshare", "--net", "--", "sleep", "3600"])
        processes.append(peer)
        deadline = time.monotonic() + 3
        while os.readlink(f"/proc/{peer.pid}/ns/net") == os.readlink("/proc/self/ns/net"):
            assert time.monotonic() < deadline
            time.sleep(.01)
        peers.append(peer.pid)
        port, guest = f"port{number}", f"eth{number}"
        run("ip", "link", "add", port, "type", "veth", "peer", "name", guest)
        run("ip", "link", "set", guest, "netns", str(peer.pid))
        run("ip", "link", "set", port, "master", "br-lan")
        run("ip", "link", "set", port, "up")
        net(peer.pid, "ip", "link", "set", "lo", "up")
        net(peer.pid, "ip", "link", "set", guest, "address", f"02:00:00:00:00:0{number}")
        net(peer.pid, "ip", "addr", "add", f"10.0.0.{number}/24", "dev", guest)
        net(peer.pid, "ip", "link", "set", guest, "up")
        net(peer.pid, "ip", "link", "add", "vx0", "type", "vxlan", "id", "5001", "local", f"10.0.0.{number}", "remote", f"10.0.0.{3-number}", "dev", guest, "dstport", "4789")
        net(peer.pid, "ip", "addr", "add", f"172.16.0.{number}/24", "dev", "vx0")
        net(peer.pid, "ip", "link", "set", "vx0", "up")
    http = subprocess.Popen(["nsenter", "--target", str(peers[1]), "--net", "--", sys.executable, "-m", "http.server", "8000", "--bind", "0.0.0.0"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    processes.append(http)
    with tempfile.TemporaryDirectory(prefix="vmctl-network-real-") as directory:
        fixture = Path(directory)
        vm = fixture / "vm"
        shutil.copy(ROOT / "crates/server/tests/fake_vm.py", vm)
        vm.chmod(0o755)
        manifest = fixture / "vm.yaml"
        manifest.write_text("version: '0.6'\nname: lab\nnetworks:\n  lan: {}\nvms:\n  app:\n    image: fixture\n    nics:\n      - network: lan\n  worker:\n    image: fixture\n    nics:\n      - network: lan\n")
        (fixture / "manifest").write_text(str(manifest))
        for file in ("state", "worker-state"): (fixture / file).write_text("running")
        def machine(number):
            return {"nics": [{"network_name": "lan", "network_id": "n1", "mac": "" if "--attachments" in sys.argv else f"02:00:00:00:00:0{number}"}], "runtime": {"nics": [{"network_id": "n1", "namespace_pid": os.getpid(), **({"tap": f"port{number}"} if "--attachments" in sys.argv else {})}]}}
        (fixture / "capture-metadata.json").write_text(json.dumps({"app": machine(1), "worker": machine(2)}))
        server = subprocess.Popen([str(ROOT / "target/debug/vmctl-viz-server"), "--listen", "127.0.0.1:0", "--vm-bin", str(vm)], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        processes.append(server)
        line = server.stdout.readline().strip()
        assert line.startswith("Launcher: "), line
        origin, token = parse_launcher(line.removeprefix("Launcher: "))
        def api(route, body=None):
            request = Request(origin + "/api" + route, headers={**auth_headers(token), "Content-Type": "application/json"}, data=None if body is None else json.dumps(body).encode())
            with urlopen(request, timeout=5) as response: return json.load(response)
        deadline = time.monotonic() + 10
        while not (stacks := api("/snapshot")["stacks"]):
            assert time.monotonic() < deadline
            time.sleep(.1)
        capture = api(f"/stacks/{stacks[0]['id']}/network", {})["id"]
        route = f"/network/{capture}"
        deadline = time.monotonic() + 10
        while True:
            snapshot = api(route)
            assert all(link["state"] != "error" for link in snapshot["links"]), snapshot
            if all(link["state"] == "capturing" for link in snapshot["links"]): break
            assert time.monotonic() < deadline
            time.sleep(.1)
        time.sleep(.2)
        for destination in ("10.0.0.2", "172.16.0.2"):
            net(peers[0], "curl", "--noproxy", "*", "--connect-timeout", "3", "--max-time", "5", "--fail", "--silent", "--show-error", f"http://{destination}:8000/")
        deadline = time.monotonic() + 5
        while True:
            snapshot = api(route)
            flows = snapshot["flows"]
            plain = [f for f in flows if f["protocol"] == "TCP" and f["vni"] is None and f["destination"]["port"] == 8000]
            overlay = [f for f in flows if f["protocol"] == "TCP" and f["vni"] == 5001 and f["destination"]["port"] == 8000]
            if plain and overlay: break
            assert time.monotonic() < deadline, snapshot
            time.sleep(.1)
        assert any(f["source"]["vm"] == "app" for f in plain), plain
        assert any(f["destination"]["vm"] == "worker" for f in plain), plain
        if "--attachments" in sys.argv:
            assert all((f["source"]["vm"] is None) != (f["destination"]["vm"] is None) for f in flows), flows
            assert {l["interface"] for l in snapshot["links"]} == {"port1", "port2"}
            assert any(f["source"]["vm"] == "app" for f in overlay), overlay
            assert any(f["destination"]["vm"] == "worker" for f in overlay), overlay
        assert overlay[0]["source"]["ip"] == "172.16.0.1", overlay
        assert overlay[0]["outer_source"] == "10.0.0.1", overlay
        api(route + "/close", {})
        print(f"Real capture passed: {len(flows)} flow buckets, plain curl + VXLAN VNI 5001 curl, correct VM and inner/outer attribution.")
finally:
    for process in reversed(processes):
        if process.poll() is None:
            process.terminate()
            try: process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=3)
