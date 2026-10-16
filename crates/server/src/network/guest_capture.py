"""Ephemeral native-NIC observer, streamed over vmctl's out-of-band vsock SSH.

No files or network configuration are changed in the guest. Stdin heartbeats
bound the worker's lifetime even if SSH disconnects while the NIC is idle or
stdout is blocked. Output is the same direction-prefixed pcap as the TAP worker.
"""
import os
from pathlib import Path
import select
import signal
import socket
import struct
import sys
import time

SNAPLEN = 256
LEASE_SECONDS = 10


def expired(_signal, _frame):
    raise SystemExit("guest capture lease expired")


def write_all(out, data):
    remaining = memoryview(data)
    while remaining:
        written = out.write(remaining)
        if not written:
            raise BrokenPipeError("capture output closed")
        remaining = remaining[written:]


def capture(mac):
    signal.signal(signal.SIGALRM, expired)
    signal.alarm(LEASE_SECONDS)
    matches = [p.parent.name for p in Path("/sys/class/net").glob("*/address")
               if p.read_text().strip().lower() == mac.lower()]
    if len(matches) != 1:
        raise RuntimeError(f"native NIC MAC {mac}: expected one guest interface, found {len(matches)}")
    with socket.socket(socket.AF_PACKET, socket.SOCK_RAW, socket.htons(3)) as sock:
        sock.bind((matches[0], 0))
        # USER0 pcap: one byte (1=into VM, 0=out of VM), then Ethernet.
        out = sys.stdout.buffer
        write_all(out, struct.pack("<IHHIIII", 0xA1B2C3D4, 2, 4, 0, 0, SNAPLEN + 1, 147))
        out.flush()
        frame = bytearray(SNAPLEN)
        pending = bytearray()
        flushed = time.monotonic()
        while True:
            ready, _, _ = select.select([sock, 0], [], [], 0.1)
            if 0 in ready:
                if not os.read(0, 4096):
                    return
                signal.alarm(LEASE_SECONDS)
            if sock in ready:
                length, _, _, address = sock.recvmsg_into([frame], 0, socket.MSG_TRUNC)
                # Unlike a host TAP, PACKET_OUTGOING here means out of the VM.
                inbound = address[2] != socket.PACKET_OUTGOING
                timestamp = time.time_ns()
                size = min(length, SNAPLEN)
                pending.extend(struct.pack("<IIIIB", timestamp // 1_000_000_000,
                                           timestamp % 1_000_000_000 // 1000,
                                           size + 1, length + 1, inbound))
                pending.extend(frame[:size])
            now = time.monotonic()
            if pending and (len(pending) >= 65536 or now - flushed >= 0.1):
                write_all(out, pending)
                out.flush()
                pending.clear()
                flushed = now


if __name__ == "__main__":
    try:
        capture(sys.argv[1])
    except (BrokenPipeError, KeyboardInterrupt):
        pass
    except Exception as error:
        print(f"guest packet capture unavailable: {error}", file=sys.stderr)
        sys.exit(1)
