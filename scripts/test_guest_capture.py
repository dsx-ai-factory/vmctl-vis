#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Native peer attribution and namespace discovery regression checks."""
import importlib.util
from pathlib import Path
import tempfile
import unittest

path = Path(__file__).resolve().parents[1] / 'crates/server/src/network/guest_capture.py'
spec = importlib.util.spec_from_file_location('guest_capture', path)
worker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(worker)


class PeerCaptureTests(unittest.TestCase):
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
