#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Exercise the real guest observer in a disposable user/network namespace.

Checks both directions, bounded prefixes/full lengths, idle EOF/lease cleanup,
and refusal to select a missing or ambiguous MAC. No host interfaces change.
Requires Linux, Python 3, unshare, mount and ip; does not require root or VMs.
"""
import os
from pathlib import Path
import select
import socket
import struct
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
WORKER = ROOT / "crates/server/src/network/guest_capture.py"
MAC = "02:00:00:00:00:01"
if "--inside" not in sys.argv:
    subprocess.run(["unshare", "--user", "--map-root-user", "--net", "--mount", "--",
                    sys.executable, __file__, "--inside"], check=True)
    sys.exit(0)


def run(*args):
    subprocess.run(args, check=True, stdout=subprocess.DEVNULL)


def read_exact(process, length):
    data = bytearray()
    deadline = time.monotonic() + 3
    while len(data) < length:
        assert time.monotonic() < deadline, "capture read timed out"
        if select.select([process.stdout], [], [], 0.1)[0]:
            part = os.read(process.stdout.fileno(), length - len(data))
            assert part, process.stderr.read().decode()
            data.extend(part)
    return data


def start(mac=MAC):
    return subprocess.Popen([sys.executable, "-u", str(WORKER), mac],
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE)


run("mount", "-t", "sysfs", "sysfs", "/sys")
run("ip", "link", "add", "nic-test", "type", "veth", "peer", "name", "peer-test")
run("ip", "link", "set", "nic-test", "address", MAC)
for name in ("nic-test", "peer-test"):
    run("ip", "link", "set", name, "up")

processes = []
try:
    process = start()
    processes.append(process)
    assert struct.unpack("<IHHIIII", read_exact(process, 24))[-2:] == (257, 147)
    for name, inbound in (("peer-test", 1), ("nic-test", 0)):
        with socket.socket(socket.AF_PACKET, socket.SOCK_RAW) as sender:
            sender.bind((name, 0))
            # Experimental Ethernet type makes these frames easy to distinguish
            # from any automatic IPv6 packets without relying on IP routing.
            payload = bytes.fromhex("02000000000102000000000288b5") + bytes(1400)
            sender.send(payload)
        while True:
            seconds, micros, size, length = struct.unpack("<IIII", read_exact(process, 16))
            frame = read_exact(process, size)
            if frame[13:15] == bytes.fromhex("88b5"):
                assert frame[0] == inbound, (name, frame[0])
                assert size == 257 and length == len(payload) + 1, (size, length)
                assert frame[1:] == payload[:256]
                assert abs(seconds - time.time()) < 3 and micros < 1_000_000
                break
    process.stdin.close()
    assert process.wait(timeout=3) == 0, process.stderr.read().decode()

    # No packets or EOF are needed to stop an abandoned observer.
    process = start()
    processes.append(process)
    read_exact(process, 24)
    time.sleep(1)
    process.stdin.write(b"1\n")
    process.stdin.flush()
    assert process.wait(timeout=12) != 0
    assert b"lease expired" in process.stderr.read()

    # The lease also interrupts a producer blocked on an unread stdout pipe.
    process = start()
    processes.append(process)
    read_exact(process, 24)
    with socket.socket(socket.AF_PACKET, socket.SOCK_RAW) as sender:
        sender.bind(("peer-test", 0))
        for _ in range(4000):
            sender.send(payload)
    assert process.wait(timeout=12) != 0
    assert b"lease expired" in process.stderr.read()

    for ambiguous in (False, True):
        if ambiguous:
            run("ip", "link", "set", "peer-test", "address", MAC)
        process = start(MAC if ambiguous else "02:00:00:00:00:ff")
        processes.append(process)
        output, errors = process.communicate(timeout=3)
        assert process.returncode != 0 and not output
        assert f"found {2 if ambiguous else 0}".encode() in errors, errors
    print("Guest capture passed: real inbound/outbound frames, full lengths with bounded prefixes, EOF and lease cleanup, unique MAC selection.")
finally:
    for process in processes:
        if process.poll() is None:
            process.kill()
        process.wait(timeout=3)
