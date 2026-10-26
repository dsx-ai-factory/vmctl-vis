"""Protect complete-interface updates and persistent write evidence."""
import contextlib
import copy
import io
import ipaddress
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import configure
import test_configuration
from test_configuration import NETWORKS


class WriteSafetyTests(unittest.TestCase):
    def setUp(self):
        self.output = contextlib.redirect_stdout(io.StringIO())
        self.output.__enter__()
        self.addCleanup(self.output.__exit__, None, None, None)

    def inventory(self):
        rows = test_configuration.ConfigurationTests().nico_inventory()
        for n in NETWORKS:
            rows['/instance/' + n['instance']].update(id=n['instance'], secondaryVpcIds=[], interfaces=[{
                'vpcPrefixId': n['prefix'], 'isPhysical': True, 'status': 'Ready',
                'ipAddresses': [str(ipaddress.ip_network(n['cidr']).network_address + 1)]}])
        return rows

    def test_reapply_refuses_to_overwrite_extra_or_changed_interfaces(self):
        rows = self.inventory()
        configure.host_preflight(rows.__getitem__, NETWORKS, 1)
        for change in ('extra', 'prefix', 'profile', 'secondary', 'address'):
            bad = copy.deepcopy(rows)
            host = bad['/instance/' + NETWORKS[0]['instance']]
            if change == 'extra':
                host['interfaces'].append(copy.deepcopy(host['interfaces'][0]))
            elif change == 'prefix':
                host['interfaces'][0]['vpcPrefixId'] = NETWORKS[1]['prefix']
            elif change == 'profile':
                host['interfaces'][0]['inlineRoutingProfile'] = {'routingProfileId': 'custom'}
            elif change == 'secondary':
                host['secondaryVpcIds'] = [NETWORKS[1]['nicoVpc']]
            else:
                host['interfaces'][0]['ipAddresses'] = ['10.123.0.11']
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                configure.host_preflight(bad.__getitem__, NETWORKS, 1)

    def test_write_is_not_retried_and_request_survives_failure(self):
        with tempfile.TemporaryDirectory() as temporary:
            journal = Path(temporary)
            with patch.object(configure.configuration, 'nico_get', return_value=self.inventory().__getitem__), \
                    patch.object(configure.api, 'run_query', side_effect=RuntimeError('HTTP error')) as write:
                with self.assertRaisesRegex(RuntimeError, 'HTTP error'):
                    configure.configure('nico-host1', NETWORKS, journal / 'auth', journal)
                self.assertEqual(write.call_count, 1)
            self.assertTrue((journal / 'before.json').is_file())
            self.assertTrue((journal / 'dispatch.json').is_file())
            self.assertEqual(json.loads((journal / 'request.json').read_text()),
                             configure.host_payload(NETWORKS[0]))
            self.assertFalse((journal / 'after.json').exists())

    def test_success_requires_readback_not_just_the_patch_response(self):
        rows = self.inventory()
        response = copy.deepcopy(rows['/instance/' + NETWORKS[0]['instance']])

        def write(*_):
            rows['/instance/' + NETWORKS[0]['instance']]['interfaces'][0]['ipAddresses'] = ['10.123.0.11']
            return response

        with tempfile.TemporaryDirectory() as temporary, \
                patch.object(configure.configuration, 'nico_get', return_value=rows.__getitem__), \
                patch.object(configure.api, 'run_query', side_effect=write):
            with self.assertRaisesRegex(RuntimeError, 'expected address'):
                configure.configure('nico-host1', NETWORKS, Path('/unused'), Path(temporary))

    def test_storage_update_preserves_all_members_and_tags(self):
        rows = test_configuration.ConfigurationTests().netris_inventory()
        cluster = rows['/api/v2/server-cluster/1']
        cluster['tags'] = ['managed-by=nico-netris-example', 'keep-me']
        _, payload = configure.storage_preflight(rows.__getitem__, NETWORKS)
        self.assertEqual(payload, {'tags': cluster['tags'], 'servers': cluster['servers']})
        cluster['tags'] = ['unrelated-owner']
        with self.assertRaisesRegex(RuntimeError, 'not owned'):
            configure.storage_preflight(rows.__getitem__, NETWORKS)

    def test_readiness_waits_for_both_hosts_without_repeating_writes(self):
        rows = self.inventory()
        first = rows['/instance/' + NETWORKS[0]['instance']]
        first['status'] = 'Configuring'

        def finish(_):
            first['status'] = 'Ready'

        with tempfile.TemporaryDirectory() as temporary, \
                patch.object(configure.configuration, 'nico_get', return_value=rows.__getitem__), \
                patch.object(configure.time, 'sleep', side_effect=finish) as wait, \
                patch.object(configure.api, 'run_query') as write:
            configure.await_ready(NETWORKS, Path(temporary))
            self.assertEqual(wait.call_count, 1)
            write.assert_not_called()
            self.assertTrue(all(row['status'] == 'Ready' for row in
                json.loads((Path(temporary) / 'ready.json').read_text())))


if __name__ == '__main__':
    unittest.main()
