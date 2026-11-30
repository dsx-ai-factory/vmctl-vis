#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Native peer attribution and namespace discovery regression checks."""
import fcntl
import importlib.util
import os
from pathlib import Path
import resource
import socket
import tempfile
import unittest
from unittest import mock

path = Path(__file__).resolve().parents[1] / 'crates/server/src/network/guest_capture.py'
spec = importlib.util.spec_from_file_location('guest_capture', path)
worker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(worker)


class PeerCaptureTests(unittest.TestCase):
    def test_refresh_captures_more_than_128_interfaces_and_removes_stale_ones(self):
        interfaces = [(i, Path('/proc/self/ns/net'), f'nic-{i}',
                       '02:00:00:02:81:1c', i) for i in range(257)]
        sockets = {}
        libc = mock.Mock()
        libc.setns.return_value = 0
        with mock.patch.object(worker.ctypes, 'CDLL', return_value=libc), \
                mock.patch.object(worker, 'native_interfaces', return_value=interfaces) as discover, \
                mock.patch.object(worker.socket, 'if_nametoindex',
                                  side_effect=lambda name: int(name.split('-')[1])), \
                mock.patch.object(worker, 'packet_socket', side_effect=lambda _: mock.Mock()):
            worker.refresh_peers(sockets, '0000:03:00.0')
            self.assertEqual(len(sockets), len(interfaces))
            before = dict(sockets)
            discover.return_value = interfaces[1:]
            worker.refresh_peers(sockets, '0000:03:00.0')
            self.assertEqual(len(sockets), len(interfaces) - 1)
            for key, (sock, _) in before.items():
                if key in sockets:
                    self.assertIs(sockets[key][0], sock)
                    sock.close.assert_not_called()
                else:
                    sock.close.assert_called_once()

    def test_readiness_supports_descriptors_above_select_limit(self):
        soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
        if hard != resource.RLIM_INFINITY and hard <= 1024:
            self.skipTest('hard file descriptor limit does not allow fd 1024')
        high_fd = None
        try:
            if soft != resource.RLIM_INFINITY and soft <= 1024:
                resource.setrlimit(resource.RLIMIT_NOFILE, (1025, hard))
            reader, writer = socket.socketpair()
            with reader, writer:
                high_fd = fcntl.fcntl(reader, fcntl.F_DUPFD_CLOEXEC, 1024)
                with socket.socket(fileno=high_fd) as high_reader:
                    high_fd = None  # The socket now owns the duplicate.
                    self.assertGreaterEqual(high_reader.fileno(), 1024)
                    writer.sendall(b'packet')
                    self.assertIn(high_reader, worker.readable([high_reader], 0.1))
                    self.assertEqual(high_reader.recv(6), b'packet')
                    writer.close()
                    self.assertIn(high_reader, worker.readable([high_reader], 0.1))
                    self.assertEqual(high_reader.recv(1), b'')
        finally:
            if high_fd is not None:
                os.close(high_fd)
            resource.setrlimit(resource.RLIMIT_NOFILE, (soft, hard))

    def test_only_actual_native_endpoint_delivery_is_attributed(self):
        host = bytes.fromhex('020000020002')
        gateway = bytes.fromhex('02000002811c')
        uplink = bytes.fromhex('020000020101')
        request = gateway + host + b'\x08\x00' + bytes(40)
        response = host + gateway + b'\x08\x00' + bytes(40)
        self.assertTrue(worker.peer_frame(request, True, gateway, {host}))
        self.assertTrue(worker.peer_frame(response, False, gateway, {host}))
        # The same frame traversing another interface must not create a second
        # DPU observation; neither may another peer, encapsulation or broadcast.
        for frame, inbound, local, peers in (
                (request, True, uplink, {host}),
                (request, False, gateway, {host}),
                (request, True, gateway, {uplink}),
                (uplink + gateway + b'\x08\x00' + request, False, uplink, {host}),
                (b'\xff' * 6 + host + b'\x08\x06' + bytes(28), True, gateway, {host}),
                (b'', True, gateway, {host})):
            with self.subTest(frame=frame, inbound=inbound):
                self.assertFalse(worker.peer_frame(frame, inbound, local, peers))

    def test_discovers_moved_sf_and_rejects_foreign_pci_and_wrong_sysfs(self):
        with tempfile.TemporaryDirectory() as directory:
            proc = Path(directory)
            for pid, interface, pci, visible in (
                    ('1', 'wrong-view', '0000:03:00.0', False),
                    ('2', 'renamed-sf', '0000:03:00.0', True),
                    ('3', 'foreign', '0000:04:00.0', True)):
                p = proc / pid
                (p / 'ns').mkdir(parents=True)
                # Processes 1 and 2 share a netns, but only 2 has its sysfs mount.
                if pid == '2':
                    (p / 'ns/net').symlink_to(proc / '1/ns/net')
                else:
                    (p / 'ns/net').touch()
                net = p / 'root/sys/class/net'
                net.mkdir(parents=True)
                actual = p / 'root/sys/devices' / pci / 'auxiliary.sf.29/net' / interface
                actual.mkdir(parents=True)
                (net / interface).symlink_to(actual)
                (actual / 'address').write_text('02:00:00:02:81:1c\n')
                (actual / 'ifindex').write_text('166\n')
                (actual / 'flags').write_text('0x1003\n')
                (p / 'net').mkdir()
                (p / 'net/dev').write_text(f'{interface if visible else "eth0"}: 0 0\n')
            found = list(worker.native_interfaces('0000:03:00.0', proc))
            self.assertEqual(len(found), 1)
            self.assertEqual(found[0][2:], ('renamed-sf', '02:00:00:02:81:1c', 166))


if __name__ == '__main__':
    unittest.main()
