#!/usr/bin/env python3
"""Streaming pcap fixture for UI/API tests. Does not open a network interface."""
import json
import os
import struct
import sys
import time
from pathlib import Path

root = Path(__file__).parent
interface = sys.argv[sys.argv.index("-i") + 1]
(root / (interface + ".pid")).write_text(str(os.getpid()))
with (root / "capture-args").open("a") as file:
    file.write(json.dumps(sys.argv[1:]) + "\n")

def frame(reverse=False, protocol=6):
    a, b = (2, 1) if reverse else (1, 2)
    eth = bytes([2, 0, 0, 0, 0, b, 2, 0, 0, 0, 0, a, 8, 0])
    ip = bytearray(20)
    ip[0] = 0x45
    ip[9] = protocol
    ip[12:16] = bytes([10, 0, 0, a])
    ip[16:20] = bytes([10, 0, 0, b])
    tcp = bytearray(20)
    tcp[:4] = struct.pack("!HH", *( (80, 40000) if reverse else (40000, 80) ))
    tcp[12] = 0x50
    ip[2:4] = struct.pack("!H", len(ip) + len(tcp))
    return eth + ip + tcp

def packet(reverse=False, vni=None):
    inner = frame(reverse)
    if vni is None:
        return inner
    outer = bytearray(frame(reverse, 17)[:34])
    outer[26:30] = bytes([192, 0, 2, 2 if reverse else 1])
    outer[30:34] = bytes([192, 0, 2, 1 if reverse else 2])
    udp = struct.pack("!HHHH", 45000, 4789, 16 + len(inner), 0)
    vxlan = bytes([8, 0, 0, 0]) + vni.to_bytes(3, "big") + b"\0"
    outer[16:18] = struct.pack("!H", 20 + len(udp) + len(vxlan) + len(inner))
    return outer + udp + vxlan + inner

out = sys.stdout.buffer
out.write(struct.pack("<IHHIIII", 0xa1b2c3d4, 2, 4, 0, 0, 256, 1))
out.flush()
index = 0
try:
    while True:
        for reverse in (False, True):
            data = packet(reverse, (5001 if index % 2 else 5002) if interface == "br-fabric" else None)
            now = time.time()
            out.write(struct.pack("<IIII", int(now), int(now % 1 * 1000000), len(data), len(data)))
            out.write(data)
        out.flush()
        index += 1
        time.sleep(.12)
except BrokenPipeError:
    pass
