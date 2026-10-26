"""Guard against a successful-looking demo with mismatched or permissive state."""
import contextlib
import copy
import io
import json
from pathlib import Path
import unittest
from unittest.mock import patch

import configuration as config
from build import validate


NETWORKS = json.loads((Path(__file__).parent / 'networks.json').read_text())
POLICY = """vrf Vrf_2
 vni 3
exit-vrf
!
vrf Vrf_3
 vni 8
exit-vrf
!
router bgp 4200000112 vrf Vrf_2
 address-family l2vpn evpn
  route-target import 0:3
  route-target import 4266030000:3
  route-target export 0:3
  route-target export 4266030000:3
 exit-address-family
!
router bgp 4200000112 vrf Vrf_3
 address-family l2vpn evpn
  route-target import 0:8
  route-target import 4266030000:8
  route-target export 0:8
  route-target export 4266030000:8
 exit-address-family
!
"""


class ConfigurationTests(unittest.TestCase):
    def setUp(self):
        self.output = contextlib.redirect_stdout(io.StringIO())
        self.output.__enter__()
        self.addCleanup(self.output.__exit__, None, None, None)

    def test_fabric_requires_applied_vni_and_matching_import_export(self):
        self.assertEqual(len(config.route_policy(POLICY, NETWORKS, 4266030000)), 2)
        for bad in (
                POLICY.replace(' vni 3\n', ' vni 99\n'),
                POLICY.replace('  route-target export 4266030000:3\n', ''),
                POLICY.replace('vrf Vrf_2\n address-family', 'vrf unrelated\n address-family')):
            with self.subTest(config=bad), self.assertRaises(RuntimeError):
                config.route_policy(bad, NETWORKS, 4266030000)

    def test_cross_vpc_target_cannot_pass(self):
        for direction in ('import', 'export'):
            for asn in (0, 4266030000):
                bad = POLICY.replace('  route-target import 0:3',
                    f'  route-target {direction} {asn}:8\n  route-target import 0:3')
                with self.subTest(direction=direction, asn=asn):
                    with self.assertRaisesRegex(RuntimeError, 'cross-VPC'):
                        config.route_policy(bad, NETWORKS, 4266030000)

    def nico_inventory(self):
        rows = {}
        for number, n in enumerate(NETWORKS, 1):
            rows['/vpc/' + n['nicoVpc']] = dict(id=n['nicoVpc'], name=n['name'],
                                                status='Ready', vni=n['vni'])
            rows['/vpc-prefix/' + n['prefix']] = dict(vpcId=n['nicoVpc'], status='Ready', prefix=n['cidr'])
            rows['/instance/' + n['instance']] = dict(status='Ready', vpcId=n['nicoVpc'],
                                                      name=n['name'], machineId=str(number))
            rows['/machine/' + str(number)] = dict(serialNumber=f'020000{number:02d}0004')
        return rows

    def test_nico_checks_both_controller_bindings_and_physical_host_identity(self):
        rows = self.nico_inventory()
        config.nico_configuration(rows.__getitem__, NETWORKS)
        for path, key, value in (
                ('/vpc/' + NETWORKS[0]['nicoVpc'], 'vni', 8),
                ('/vpc-prefix/' + NETWORKS[0]['prefix'], 'vpcId', NETWORKS[1]['nicoVpc']),
                ('/instance/' + NETWORKS[1]['instance'], 'status', 'Error'),
                ('/machine/2', 'serialNumber', '020000010004')):
            bad = copy.deepcopy(rows)
            bad[path][key] = value
            with self.subTest(path=path), self.assertRaises(RuntimeError):
                config.nico_configuration(bad.__getitem__, NETWORKS)

    def netris_inventory(self):
        rows = {}
        for n in NETWORKS:
            rows['/api/v2/vpc/' + str(n['netrisVpc'])] = dict(id=n['netrisVpc'],
                                                            name=n['name'], vni=n['vni'])
            rows['/api/v2/server-cluster/' + str(n['cluster'])] = {
                'id': n['cluster'], 'state': 'active', 'vpc': {'id': n['netrisVpc']},
                'servers': [{'id': index + n['cluster'] * 10, 'name': name, 'shared': False}
                            for index, name in enumerate(n['storageNames'])]}
        return rows

    def test_netris_checks_storage_vni_and_membership(self):
        rows = self.netris_inventory()
        config.netris_configuration(rows.__getitem__, NETWORKS)
        cluster = '/api/v2/server-cluster/' + str(NETWORKS[0]['cluster'])
        for change in ({'servers': []}, {'vpc': {'id': NETWORKS[1]['netrisVpc']}},
                       {'state': 'deleted'},
                       {'servers': [{'id': 11, 'name': NETWORKS[0]['storageName'], 'shared': True}]}):
            bad = copy.deepcopy(rows)
            bad[cluster].update(change)
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                config.netris_configuration(bad.__getitem__, NETWORKS)

    def test_empty_second_cluster_matches_the_coworker_workflow(self):
        networks = copy.deepcopy(NETWORKS)
        networks[1]['storageNames'] = []
        rows = self.netris_inventory()
        rows['/api/v2/server-cluster/' + str(networks[1]['cluster'])].pop('servers')
        config.netris_configuration(rows.__getitem__, networks)

    def test_builder_rejects_a_reachable_negative_target(self):
        networks = copy.deepcopy(NETWORKS)
        networks[0]['storageNames'].remove(networks[1]['storageName'])
        networks[1]['storageNames'].append(networks[1]['storageName'])
        with self.assertRaisesRegex(ValueError, 'Storage 1 must belong'):
            validate(networks)

    def test_netris_rejects_storage_in_the_wrong_cluster(self):
        rows = self.netris_inventory()
        first = rows['/api/v2/server-cluster/1']
        second = rows['/api/v2/server-cluster/2']
        second['servers'].append(first['servers'].pop())
        with self.assertRaisesRegex(RuntimeError, 'storage membership'):
            config.netris_configuration(rows.__getitem__, NETWORKS)

    def storage(self, export, storage=1):
        address = json.dumps([{'mtu': 9000, 'addr_info': [{'local': NETWORKS[storage - 1]['storageAddress']}]}])
        with patch.object(config, 'command', side_effect=[address, export]):
            config.storage_configuration(NETWORKS, storage)

    def test_nfs_permissions_must_not_explain_denial(self):
        for storage in (1, 2):
            for client in ('<world>', '*', '10.123.0.0/24'):
                self.storage(f'/srv/nfs/vpc\n\t{client}(sync,rw,root_squash)\n', storage)
        for export in (
                '/srv/nfs/vpc 10.123.0.8/29(rw,root_squash)\n',
                '/srv/nfs/vpc <world>(ro,root_squash)\n',
                '/srv/nfs/vpc <world>(rw,no_root_squash)\n',
                '/other <world>(rw,root_squash)\n'):
            with self.subTest(export=export), self.assertRaises(RuntimeError):
                self.storage(export)

    def test_builder_rejects_ambiguous_vpcs_before_writing(self):
        validate(NETWORKS)
        for field in ('nicoVpc', 'instance', 'cluster', 'netrisVpc', 'vni', 'cidr'):
            networks = copy.deepcopy(NETWORKS)
            networks[1][field] = networks[0][field]
            with self.subTest(field=field), self.assertRaises(ValueError):
                validate(networks)


if __name__ == '__main__':
    unittest.main()
