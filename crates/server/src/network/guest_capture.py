# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Ephemeral native-NIC observer, streamed over vmctl's out-of-band vsock SSH.

No files or network configuration are changed in the guest. Stdin heartbeats
bound the worker's lifetime even if SSH disconnects while the NIC is idle or
stdout is blocked. Output is the same direction-prefixed pcap as the TAP worker.
"""
import os
import ctypes
import errno
import json
from pathlib import Path
import re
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


def native_interfaces(pci_address, proc=Path('/proc')):
    """Read each netns through its own sysfs mount, retaining a live namespace fd.

    PCI ancestry is checked instead of interface/container names. SF interfaces
    can move into an HBN or another service namespace without changing ownership.
    No process arguments, environment, or guest configuration are read.
    """
    seen = set()
    for process in sorted(proc.glob('[0-9]*'), key=lambda p: int(p.name)):
        try:
            namespace = process / 'ns/net'
            identity = namespace.stat().st_ino
            if identity in seen:
                continue
            directory = process / 'root/sys/class/net'
            interfaces = list(directory.iterdir())
            names = {line.split(':', 1)[0].strip() for line in
                     (process / 'net/dev').read_text().splitlines() if ':' in line}
            # One process can share a netns but retain another namespace's
            # sysfs mount. Only claim it once that mount exposes a native NIC.
            found = []
            for interface in interfaces:
                try:
                    if interface.name not in names:
                        continue
                    ancestry = os.readlink(interface).split('/')
                    if pci_address not in ancestry:
                        continue
                    if not int((interface / 'flags').read_text(), 16) & 1:
                        continue
                    found.append((interface.name,
                                  (interface / 'address').read_text().strip().lower(),
                                  int((interface / 'ifindex').read_text())))
                except (OSError, ValueError):
                    continue
            if found:
                seen.add(identity)
                for name, mac, index in found:
                    yield identity, namespace, name, mac, index
        except OSError:
            continue  # A process/namespace can exit during discovery.


def peer_frame(frame, inbound, local_mac, peers):
    """Observe actual delivery to/from a native guest endpoint, never transit.

    Requiring its own MAC excludes representor copies and encapsulated uplink
    traffic. The peer set comes from the same logical device's host attachments.
    Broadcast/multicast and unknown peers are deliberately not attributed.
    """
    if len(frame) < 14:
        return False
    destination, source = bytes(frame[:6]), bytes(frame[6:12])
    return ((destination == local_mac and source in peers) if inbound else
            (source == local_mac and destination in peers))


def packet_socket(interface):
    sock = socket.socket(socket.AF_PACKET, socket.SOCK_RAW, 0)
    try:
        sock.bind((interface, 3))
        sock.setblocking(False)
        return sock
    except BaseException:
        sock.close()
        raise


def refresh_peers(sockets, pci_address):
    libc = ctypes.CDLL(None, use_errno=True)
    def enter(fd):
        if libc.setns(fd, 0x40000000) != 0:  # CLONE_NEWNET
            error = ctypes.get_errno()
            raise OSError(error, os.strerror(error))
    original = os.open('/proc/self/ns/net', os.O_RDONLY)
    live = set()
    try:
        for identity, namespace, name, mac, index in native_interfaces(pci_address):
            key = (identity, index, mac)
            live.add(key)
            if key in sockets:
                continue
            try:
                with namespace.open() as ns:
                    enter(ns.fileno())
                    # Verify against the actual netns; a mismatched sysfs mount
                    # must not bind an unrelated interface with the same name.
                    if socket.if_nametoindex(name) != index:
                        continue
                    sockets[key] = (packet_socket(name), bytes.fromhex(mac.replace(':', '')))
            except OSError as error:
                if error.errno not in (errno.ENOENT, errno.ESRCH, errno.ENODEV, errno.ENXIO, errno.ENETDOWN):
                    raise
            finally:
                enter(original)
        for key in sockets.keys() - live:
            sockets.pop(key)[0].close()
    finally:
        os.close(original)


def readable(sockets, timeout):
    # poll has no select FD_SETSIZE ceiling when observing many interfaces.
    by_fd = {sock.fileno(): sock for sock in sockets}
    by_fd[0] = 0  # Heartbeats and EOF share the same wait as packet readiness.
    poller = select.poll()
    for fd in by_fd:
        poller.register(fd, select.POLLIN)
    return [by_fd[fd] for fd, _ in poller.poll(int(timeout * 1000))]


def capture(selector):
    signal.signal(signal.SIGALRM, expired)
    signal.alarm(LEASE_SECONDS)
    peer = json.loads(selector) if selector.startswith('{') else None
    sockets = {}
    if peer is not None:
        if not re.fullmatch(r'[0-9a-fA-F]{4}:[0-9a-fA-F]{2}:[0-9a-fA-F]{2}\.[0-7]', peer['pci_address']):
            raise RuntimeError('Invalid native PCI address')
        peers = {bytes.fromhex(mac.replace(':', '')) for mac in peer['peer_macs']}
        if not peers or any(len(mac) != 6 or mac[0] & 1 for mac in peers):
            raise RuntimeError('Invalid native peer MAC addresses')
        refresh_peers(sockets, peer['pci_address'])
        if not sockets:
            raise RuntimeError('Native peer interfaces unavailable')
    else:
        matches = [p.parent.name for p in Path('/sys/class/net').glob('*/address')
                   if p.read_text().strip().lower() == selector.lower()]
        if len(matches) != 1:
            raise RuntimeError(f'native NIC MAC {selector}: expected one guest interface, found {len(matches)}')
        sockets['nic'] = (packet_socket(matches[0]), None)
    try:
        # USER0 pcap: one byte (1=into VM, 0=out of VM), then Ethernet.
        out = sys.stdout.buffer
        write_all(out, struct.pack("<IHHIIII", 0xA1B2C3D4, 2, 4, 0, 0, SNAPLEN + 1, 147))
        out.flush()
        frame = bytearray(SNAPLEN)
        pending = bytearray()
        flushed = time.monotonic()
        refreshed = flushed
        while True:
            by_socket = {sock: mac for sock, mac in sockets.values()}
            ready = readable(by_socket, 0.1)
            if 0 in ready:
                if not os.read(0, 4096):
                    return
                signal.alarm(LEASE_SECONDS)
            for sock in ready:
                if sock == 0:
                    continue
                try:
                    length, _, _, address = sock.recvmsg_into([frame], 0, socket.MSG_TRUNC)
                except OSError as error:
                    if peer is None or error.errno not in (errno.ENETDOWN, errno.ENODEV):
                        raise
                    for key, (candidate, _) in list(sockets.items()):
                        if candidate is sock:
                            sockets.pop(key)[0].close()
                    continue
                # Unlike a host TAP, PACKET_OUTGOING here means out of the VM.
                inbound = address[2] != socket.PACKET_OUTGOING
                timestamp = time.time_ns()
                size = min(length, SNAPLEN)
                if peer is not None and not peer_frame(frame[:size], inbound, by_socket[sock], peers):
                    continue
                pending.extend(struct.pack("<IIIIB", timestamp // 1_000_000_000,
                                           timestamp % 1_000_000_000 // 1000,
                                           size + 1, length + 1, inbound))
                pending.extend(frame[:size])
            now = time.monotonic()
            if peer is not None and now - refreshed >= 2:
                refresh_peers(sockets, peer['pci_address'])
                if not sockets:
                    raise RuntimeError('Native peer interfaces unavailable; restart capture')
                refreshed = now
            if pending and (len(pending) >= 65536 or now - flushed >= 0.1):
                write_all(out, pending)
                out.flush()
                pending.clear()
                flushed = now
    finally:
        for sock, _ in sockets.values():
            sock.close()


if __name__ == "__main__":
    try:
        capture(sys.argv[1])
    except (BrokenPipeError, KeyboardInterrupt):
        pass
    except Exception as error:
        print(f"guest packet capture unavailable: {error}", file=sys.stderr)
        sys.exit(1)
