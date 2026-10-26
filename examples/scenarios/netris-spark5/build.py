#!/usr/bin/env python3
"""Bundle the Spark5 configuration-and-testing scenario without accessing the lab."""
import argparse
import ipaddress
import json
from pathlib import Path
import shutil
from string import Template

from api import queries
from configure import host_command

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
    for n in networks:
        ipaddress.IPv4Address(n['storageAddress'])
        if not isinstance(n.get('storageNames'), list) or any(
                not isinstance(name, str) or not name for name in n['storageNames']):
            raise ValueError('Provide each VPC storage membership list')
        if len(set(n['storageNames'])) != len(n['storageNames']):
            raise ValueError('Duplicate storage membership')
        if n.get('storageVm') not in ('nico-netris-demo-storage', 'nico-netris-demo-storage-2'):
            raise ValueError('Select storage or storage-2 from the demo topology')
        if not n.get('storageLabel') or not n.get('storageName'):
            raise ValueError('Provide each test storage name and label')
    for field in ('storageAddress', 'storageName', 'storageVm'):
        if networks[0][field] != networks[1][field]:
            raise ValueError('Both tests must target the same Storage 1 ' + field)
    if set(networks[0]['storageNames']) & set(networks[1]['storageNames']):
        raise ValueError('Storage cannot belong to both VPCs')
    if not {n['storageName'] for n in networks} <= set(networks[0]['storageNames']):
        raise ValueError('Storage 1 must belong to VPC 1')


def bundle(source, argv):
    return 'import sys\nsys.argv = ' + repr(argv) + '\n' + source.read_text()


def build(source, networks, output):
    validate(networks)
    output.mkdir(parents=True, exist_ok=True)
    scripts = output / 'scripts'
    scripts.mkdir(exist_ok=True)
    if source.resolve() != (output / 'source.yaml').resolve():
        shutil.copyfile(source, output / 'source.yaml')
    (output / 'networks.json').write_text(json.dumps(networks, indent=2) + '\n')
    for mode in ('nico', 'netris', 'fabric'):
        (scripts / (mode + '.py')).write_text(bundle(HERE / 'configuration.py',
            ['configuration.py', mode, '--networks', json.dumps(networks)]))
    for number in (1,):
        (scripts / f'storage{number}.py').write_text(bundle(HERE / 'configuration.py',
            ['configuration.py', 'storage', '--networks', json.dumps(networks),
             '--storage', str(number)]))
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
    for mode in ('nico-host1', 'nico-host2', 'netris-storage', 'nico-ready'):
        modules = 'import sys, types\n'
        for name in ('configuration', 'api'):
            modules += (f"{name} = types.ModuleType('{name}')\n"
                        f"sys.modules['{name}'] = {name}\nexec(compile("
                        + repr((HERE / (name + '.py')).read_text())
                        + f", '{name}.py', 'exec'), {name}.__dict__)\n")
        (scripts / (mode + '.py')).write_text(modules + bundle(HERE / 'configure.py',
            ['configure.py', mode, '--networks', json.dumps(networks)]))
        if mode.startswith('nico-host'):
            (scripts / (mode + '.sh')).write_text(host_command(networks[int(mode[-1]) - 1]))
    (scripts / 'inspect.py').write_text(bundle(SHARED / 'inspect.py',
        ['inspect.py', '--require-no-legacy-readers']))
    # Use the maintained workload/cleanup implementation from the isolation demo.
    for filename, host, storage, expect, seconds, readers, size in (
            ('allow.py', 1, 1, 'allow', 30, 3, 512),
            ('deny.py', 2, 1, 'deny', 30, 3, 512),
            ('recheck.py', 1, 1, 'allow', 3, 1, 16)):
        network = networks[host - 1]
        argv = ['nfs.py', expect, '--host', str(host),
                '--server', networks[storage - 1]['storageAddress'], '--cidr', network['cidr'],
                '--source', str(ipaddress.ip_network(network['cidr']).network_address + 1),
                '--seconds', str(seconds), '--readers', str(readers), '--file-mib', str(size)]
        argv.append('--wait-for-start')
        (scripts / filename).write_text(bundle(SHARED / 'nfs.py', argv))
    variables = {
        'vni1': networks[0]['vni'], 'vni2': networks[1]['vni'],
        'host1': str(ipaddress.ip_network(networks[0]['cidr']).network_address + 1),
        'host2': str(ipaddress.ip_network(networks[1]['cidr']).network_address + 1),
    }
    for number, network in enumerate(networks, 1):
        variables[f'server{number}'] = network['storageAddress']
        # JSON strings are valid YAML scalars and safely quote customized labels.
        variables[f'storage{number}_vm'] = json.dumps(network['storageVm'])
        variables[f'storage{number}_label'] = json.dumps(network['storageLabel'])
        variables[f'storage{number}_network'] = json.dumps(
            network['storageVm'].removeprefix('nico-netris-demo-'))
    template = Template((HERE / 'scenario.yaml.in').read_text())
    for filename, paused, pacing, recording in (
            ('scenario.yaml', 'false', 'demo', 'true'),
            ('live.yaml', 'true', 'demo', 'false'),
            ('check.yaml', 'false', 'test', 'false')):
        live = filename == 'live.yaml'
        (output / filename).write_text(template.substitute(
            variables, paused=paused, pacing=pacing, recording=recording,
            viewport='[1500, 960]' if live else '[2560, 1440]',
            fullscreen='false' if live else 'true', scale='1.0' if live else '1.5'))
    return output / 'scenario.yaml'


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--source', type=Path, required=True, help='Local copy of the live manifest')
    p.add_argument('--networks', type=Path, default=HERE / 'networks.json')
    p.add_argument('--output', type=Path, default=HERE / 'output')
    args = p.parse_args()
    print('Built ' + str(build(args.source, json.loads(args.networks.read_text()),
                               args.output)))


if __name__ == '__main__':
    main()
