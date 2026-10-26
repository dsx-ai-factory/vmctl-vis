#!/usr/bin/env python3
"""Reapply the demo's network bindings through live controller write APIs."""
import argparse
import contextlib
import io
import ipaddress
import json
from pathlib import Path
import shlex
import signal
import tempfile
import time

import api
import configuration


def host_payload(network):
    return {'interfaces': [{'vpcPrefixId': network['prefix'], 'isPhysical': True}]}


def write_command(method, url, payload, projection):
    return (f'curl -qfsS --config "$CURL_AUTH" --request {method} \\\n'
            f'  {shlex.quote(url)} \\\n'
            '  --header \'Content-Type: application/json\' \\\n'
            f'  --data {shlex.quote(json.dumps(payload))} \\\n'
            f'  | jq -e {shlex.quote(projection)}\n')


def host_command(network):
    return write_command('PATCH', api.NICO + '/instance/' + network['instance'],
        host_payload(network), '{name, vpcId, status, interfaces: '
        '[.interfaces[] | {vpcPrefixId, ipAddresses, status}]}')


def validate_host(row, network, *, ready=True):
    require = configuration.require
    require(row.get('vpcId') == network['nicoVpc'], 'Host VPC differs from the requested mapping')
    interfaces = row.get('interfaces', [])
    require(len(interfaces) == 1 and interfaces[0].get('vpcPrefixId') == network['prefix'],
            'Host interface differs from the requested VPC prefix')
    expected_address = str(ipaddress.ip_network(network['cidr']).network_address + 1)
    require(interfaces[0].get('status') == 'Ready'
                and interfaces[0].get('ipAddresses') == [expected_address],
                'Host network is not Ready at the expected address')
    require(row.get('status') in (('Ready',) if ready else ('Ready', 'Configuring')),
            'Host instance is not Ready' if ready else 'Host configuration failed')


def host_preflight(get, networks, number):
    # The update replaces the complete interface list. Refuse to overwrite any
    # extra attachment or routing option that is outside this prepared demo.
    network = networks[number - 1]
    row = get('/instance/' + network['instance'])
    validate_host(row, network)
    vpc = get('/vpc/' + network['nicoVpc'])
    prefix = get('/vpc-prefix/' + network['prefix'])
    machine = get('/machine/' + row['machineId'])
    configuration.require(vpc.get('status') == 'Ready' and vpc.get('vni') == network['vni']
        and prefix.get('status') == 'Ready' and prefix.get('vpcId') == network['nicoVpc']
        and prefix.get('prefix') == network['cidr']
        and machine.get('serialNumber') == f'020000{number:02d}0004',
        'Host machine or VPC prefix differs from the verified mapping')
    interface = row['interfaces'][0]
    configuration.require(not row.get('secondaryVpcIds')
        and interface.get('isPhysical') is True
        and all(interface.get(key) is None for key in
                ('subnetId', 'device', 'deviceInstance', 'virtualFunctionId',
                 'requestedIpAddress', 'inlineRoutingProfile')),
        'Host has additional network configuration; refresh the demo mapping')
    # Keep only network evidence; instance userdata and boot scripts stay private.
    return {key: row.get(key) for key in
            ('id', 'name', 'vpcId', 'status', 'interfaces', 'secondaryVpcIds')}


def storage_preflight(get, networks):
    configuration.netris_configuration(get, networks)
    row = get('/api/v2/server-cluster/' + str(networks[0]['cluster']))
    configuration.require('managed-by=nico-netris-example' in row.get('tags', []),
                          'Storage cluster is not owned by this demo')
    # PUT replaces membership. Preserve every verified member and tag. The
    # separate cluster keeps Storage 2 and its subnet in Host 2's VPC.
    payload = {'tags': row['tags'], 'servers': [
        {key: member[key] for key in ('id', 'name', 'shared')}
        for member in row.get('servers', [])]}
    return {key: row.get(key) for key in ('id', 'name', 'vpc', 'state', 'tags', 'servers')}, payload


def record(directory, name, value):
    (directory / (name + '.json')).write_text(json.dumps(value, indent=2) + '\n')


def configure(mode, networks, auth, journal):
    if mode.startswith('nico-'):
        number = int(mode[-1])
        network = networks[number - 1]
        get = configuration.nico_get()
        with contextlib.redirect_stdout(io.StringIO()):
            before = host_preflight(get, networks, number)
        payload = host_payload(network)
        source = host_command(network)
        title = f'Host {number} → VPC {number} · VNI {network["vni"]}'
    else:
        get = configuration.netris_get()
        with contextlib.redirect_stdout(io.StringIO()):
            before, payload = storage_preflight(get, networks)
        source = write_command('PUT', api.NETRIS + '/server-cluster/' + str(networks[0]['cluster']),
                               payload, '{isSuccess}')
        title = f'Storage 1 → VPC 1 · VNI {networks[0]["vni"]}'
    record(journal, 'before', before)
    record(journal, 'request', payload)
    (journal / 'command.sh').write_text(source)
    # Clear the verbose preflight evidence before showing the actual write.
    print('\033[2J\033[H' + title + '\n', flush=True)
    record(journal, 'dispatch', {'mode': mode, 'time': time.time()})
    # Never retry a mutation after an ambiguous response. The journal preserves
    # the request and previous state for readback/recovery before another run.
    response = api.run_query(source, auth)
    record(journal, 'response', response)
    if mode.startswith('nico-'):
        validate_host(response, network, ready=False)
        after = get('/instance/' + network['instance'])
        validate_host(after, network, ready=False)
        record(journal, 'after', {key: after.get(key) for key in before})
        print(f'\nHost {number} VPC request   ACCEPTED', flush=True)
    else:
        configuration.require(response.get('isSuccess') is True, 'Netris rejected the storage update')
        with contextlib.redirect_stdout(io.StringIO()):
            after, verified_payload = storage_preflight(get, networks)
        configuration.require(verified_payload == payload, 'Storage update readback differs')
        record(journal, 'after', after)
        print('\nReadback: ' + json.dumps({'vpc': after['vpc']['name'],
            'state': after['state'], 'storage': networks[0]['storageName']}), flush=True)
        print('\nStorage VPC configuration   PASS', flush=True)


def await_ready(networks, journal):
    get = configuration.nico_get()
    deadline = time.monotonic() + 600
    print('NICo · Configuration readiness\n\nInstances   Configuring', flush=True)
    while True:
        rows = [get('/instance/' + n['instance']) for n in networks]
        for row, network in zip(rows, networks):
            validate_host(row, network, ready=False)
        if all(row.get('status') == 'Ready' for row in rows):
            break
        configuration.require(time.monotonic() < deadline, 'Host network readiness timed out')
        time.sleep(2)
    for row, network in zip(rows, networks):
        validate_host(row, network)
    record(journal, 'ready', [{key: row.get(key) for key in
        ('id', 'name', 'vpcId', 'status', 'interfaces')} for row in rows])
    print('\033[2J\033[H', end='', flush=True)
    configuration.nico_configuration(get, networks)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('mode', choices=('nico-host1', 'nico-host2', 'netris-storage', 'nico-ready'))
    p.add_argument('--networks', type=json.loads, required=True)
    args = p.parse_args()
    for sig in (signal.SIGHUP, signal.SIGINT, signal.SIGTERM):
        signal.signal(sig, api.interrupted)
    # Journals intentionally survive; credentials are separate and temporary.
    journal = Path(tempfile.mkdtemp(prefix='vmctl-viz-configure-', dir='/var/tmp'))
    try:
        if args.mode == 'nico-ready':
            await_ready(args.networks, journal)
            return
        with tempfile.TemporaryDirectory(prefix='vmctl-viz-api-') as temporary:
            auth = api.curl_auth(args.mode, Path(temporary))
            configure(args.mode, args.networks, auth, journal)
    except Exception:
        print('Configuration stopped; inspect ' + str(journal), flush=True)
        raise


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        detail = str(error) if isinstance(error, RuntimeError) else type(error).__name__
        print('Configuration failed: ' + detail, flush=True)
        raise SystemExit(1)
