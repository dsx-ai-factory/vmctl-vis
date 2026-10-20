#!/usr/bin/env python3
"""Bundle the Spark5 configuration-and-testing scenario without accessing the lab."""
import argparse
import ipaddress
import json
from pathlib import Path
import shutil
from string import Template

from api import queries

HERE = Path(__file__).resolve().parent
SHARED = HERE.parent / 'netris'


def validate(networks):
    if not isinstance(networks, list) or len(networks) != 2:
        raise ValueError('Provide exactly two verified VPC mappings')
    for n in networks:
        for field in ('nicoVpc', 'prefix', 'instance'):
            if not isinstance(n.get(field), str) or not n[field]:
                raise ValueError('Missing mapping: ' + field)
        for field in ('cluster', 'netrisVpc', 'vni'):
            if type(n.get(field)) is not int or n[field] <= 0:
                raise ValueError('Invalid mapping: ' + field)
        if n['vni'] > 16777215:
            raise ValueError('VNI exceeds 16777215')
        prefix = ipaddress.IPv4Network(n['cidr'])
        if prefix.prefixlen > 30:
            raise ValueError('Compute prefix must have room for a host and gateway')
    for field in ('nicoVpc', 'prefix', 'instance', 'cluster', 'netrisVpc', 'vni'):
        if networks[0][field] == networks[1][field]:
            raise ValueError('VPC mappings must have distinct ' + field)
    if ipaddress.ip_network(networks[0]['cidr']).overlaps(ipaddress.ip_network(networks[1]['cidr'])):
        raise ValueError('Compute prefixes overlap')
    ipaddress.IPv4Address(networks[0]['storageAddress'])
    if not networks[0].get('storageName'):
        raise ValueError('VPC 1 must identify its attached storage')


def bundle(source, argv):
    return 'import sys\nsys.argv = ' + repr(argv) + '\n' + source.read_text()


def build(source, networks, output, storage_vm, storage_label):
    validate(networks)
    if storage_vm not in ('nico-netris-demo-storage', 'nico-netris-demo-storage-2'):
        raise ValueError('Select storage or storage-2 from the demo topology')
    output.mkdir(parents=True, exist_ok=True)
    scripts = output / 'scripts'
    scripts.mkdir(exist_ok=True)
    if source.resolve() != (output / 'source.yaml').resolve():
        shutil.copyfile(source, output / 'source.yaml')
    (output / 'networks.json').write_text(json.dumps(networks, indent=2) + '\n')
    for mode in ('nico', 'netris', 'fabric', 'storage'):
        (scripts / (mode + '.py')).write_text(bundle(HERE / 'configuration.py',
            ['configuration.py', mode, '--networks', json.dumps(networks)]))
    for mode, query in queries(networks).items():
        # terminal.run sends one file through a guest interpreter. Bundle the
        # shared authentication module in memory; install nothing in the guest.
        module = ("import sys, types\nconfiguration = types.ModuleType('configuration')\n"
                  "sys.modules['configuration'] = configuration\nexec(compile("
                  + repr((HERE / 'configuration.py').read_text())
                  + ", 'configuration.py', 'exec'), configuration.__dict__)\n")
        (scripts / (mode + '.py')).write_text(module + bundle(HERE / 'api.py',
            ['api.py', mode, '--networks', json.dumps(networks)]))
        (scripts / (mode + '.sh')).write_text(query)
    (scripts / 'inspect.py').write_text(bundle(SHARED / 'inspect.py',
        ['inspect.py', '--require-no-legacy-readers']))
    # Use the maintained workload/cleanup implementation from the isolation demo.
    for filename, host, expect, seconds, readers, size in (
            ('allow.py', 1, 'allow', 20, 3, 512),
            ('deny.py', 2, 'deny', 20, 3, 512),
            ('recheck.py', 1, 'allow', 3, 1, 16)):
        network = networks[host - 1]
        argv = ['nfs.py', expect, '--host', str(host),
                '--server', networks[0]['storageAddress'], '--cidr', network['cidr'],
                '--source', str(ipaddress.ip_network(network['cidr']).network_address + 1),
                '--seconds', str(seconds), '--readers', str(readers), '--file-mib', str(size),
                '--wait-for-start']
        (scripts / filename).write_text(bundle(SHARED / 'nfs.py', argv))
    variables = {
        'vni1': networks[0]['vni'], 'vni2': networks[1]['vni'],
        'server': networks[0]['storageAddress'],
        'host1': str(ipaddress.ip_network(networks[0]['cidr']).network_address + 1),
        'host2': str(ipaddress.ip_network(networks[1]['cidr']).network_address + 1),
        # JSON strings are valid YAML scalars and safely quote customized labels.
        'storage_vm': json.dumps(storage_vm),
        'storage_label': json.dumps(storage_label),
        'storage_network': json.dumps(storage_vm.removeprefix('nico-netris-demo-')),
    }
    template = Template((HERE / 'scenario.yaml.in').read_text())
    for filename, paused, pacing, recording in (
            ('scenario.yaml', 'false', 'demo', 'true'),
            ('live.yaml', 'true', 'demo', 'true'),
            ('check.yaml', 'false', 'test', 'false')):
        (output / filename).write_text(template.substitute(
            variables, paused=paused, pacing=pacing, recording=recording))
    return output / 'scenario.yaml'


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--source', type=Path, required=True, help='Local copy of the live manifest')
    p.add_argument('--networks', type=Path, default=SHARED / 'networks.json')
    p.add_argument('--output', type=Path, default=HERE / 'output')
    p.add_argument('--storage-vm', default='nico-netris-demo-storage-2')
    p.add_argument('--storage-label', default='Storage 2')
    args = p.parse_args()
    print('Built ' + str(build(args.source, json.loads(args.networks.read_text()),
                               args.output, args.storage_vm, args.storage_label)))


if __name__ == '__main__':
    main()
