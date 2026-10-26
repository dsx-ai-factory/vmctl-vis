#!/usr/bin/env python3
"""Read-only configuration evidence, executed inside the relevant guest."""
import argparse
import http.cookiejar
import ipaddress
import json
from pathlib import Path
import re
import ssl
import subprocess
import sys
import urllib.parse
import urllib.request


def read_json(opener, url, *, headers=None, payload=None):
    request = urllib.request.Request(url, headers=headers or {}, data=payload)
    with opener.open(request, timeout=90) as response:
        return json.load(response)


def nico_session():
    text = Path('/opt/nico/helm-prereqs/keycloak/realm-configmap.yaml').read_text()
    realm, _ = json.JSONDecoder().raw_decode(text[text.index('{'):])
    secrets = {c['secret'] for c in realm.get('clients', [])
               if c.get('clientId') == 'ncx-service' and c.get('secret')}
    if len(secrets) != 1:
        raise RuntimeError('Cannot resolve ncx-service in the installed realm')
    opener = urllib.request.build_opener()
    grant = urllib.parse.urlencode({'grant_type': 'client_credentials',
                                   'client_id': 'ncx-service', 'client_secret': secrets.pop()})
    token = read_json(opener, 'http://127.0.0.1:30082/realms/nico/protocol/openid-connect/token',
                      headers={'Content-Type': 'application/x-www-form-urlencoded'},
                      payload=grant.encode())['access_token']

    return opener, {'Authorization': 'Bearer ' + token}


def nico_get():
    opener, headers = nico_session()

    def get(path):
        return read_json(opener, 'http://127.0.0.1:30083/v2/org/ncx/nico' + path,
                         headers=headers)
    return get


def netris_session():
    state = Path('/var/lib/netris-bootstrap')
    cookies = http.cookiejar.CookieJar()
    # The lab ingress has a self-signed certificate; all requests stay on loopback.
    opener = urllib.request.build_opener(
        urllib.request.HTTPSHandler(context=ssl._create_unverified_context()),
        urllib.request.HTTPCookieProcessor(cookies))
    headers = {'Host': (state / 'hostname').read_text().strip(),
               'Content-Type': 'application/json'}
    result = read_json(opener, 'https://127.0.0.1/api/auth', headers=headers,
                       payload=json.dumps({'user': 'netris', 'auth_scheme_id': 1,
                           'password': (state / 'admin-password').read_text().strip()}).encode())
    if result.get('isSuccess') is not True:
        raise RuntimeError('Netris authentication failed')
    return opener, headers, cookies


def netris_get():
    opener, headers, _ = netris_session()

    def get(path):
        result = read_json(opener, 'https://127.0.0.1' + path, headers=headers)
        if result.get('isSuccess') is not True:
            raise RuntimeError('Netris inventory request failed: ' + path)
        return result['data']
    return get


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def nico_configuration(get, networks):
    rows = []
    for number, network in enumerate(networks, 1):
        vpc = get('/vpc/' + network['nicoVpc'])
        prefix = get('/vpc-prefix/' + network['prefix'])
        instance = get('/instance/' + network['instance'])
        require(vpc['id'] == network['nicoVpc'] and vpc.get('status') == 'Ready'
                and vpc.get('vni') == network['vni'], f'VPC {number}: NICo VNI or readiness changed')
        require(prefix.get('status') == 'Ready' and prefix.get('vpcId') == vpc['id']
                and prefix.get('prefix') == network['cidr'], f'VPC {number}: prefix changed')
        require(instance.get('status') == 'Ready' and instance.get('vpcId') == vpc['id'],
                f'Host {number}: instance is not Ready in the expected VPC')
        machine = get('/machine/' + instance['machineId'])
        require(machine.get('serialNumber') == f'020000{number:02d}0004',
                f'Host {number}: instance belongs to another machine')
        rows.append((number, vpc, prefix, instance, machine))
    print('NICo · Compute and networks\n')
    for number, vpc, prefix, instance, machine in rows:
        print(f'Host {number}     {instance["status"]}')
        print(f'Instance   {instance["name"]}')
        print(f'Machine    {machine["serialNumber"]}')
        print(f'VPC        {vpc["name"]}')
        print(f'VNI        {vpc["vni"]}     Prefix  {prefix["prefix"]}\n')
    print('NICo configuration   PASS', flush=True)


def netris_configuration(get, networks):
    rows = []
    all_members = []
    for number, network in enumerate(networks, 1):
        vpc = get('/api/v2/vpc/' + str(network['netrisVpc']))
        cluster = get('/api/v2/server-cluster/' + str(network['cluster']))
        members = cluster.get('servers', [])
        require(vpc['id'] == network['netrisVpc'] and vpc.get('vni') == network['vni'],
                f'VPC {number}: Netris VNI changed')
        require(cluster.get('vpc', {}).get('id') == vpc['id'] and cluster.get('state') == 'active',
                f'VPC {number}: Server Cluster is not active in the expected VPC')
        expected = set(network['storageNames'])
        require(len(members) == len(expected)
                and {s['name'] for s in members} == expected
                and all(s.get('shared') is not True for s in members),
                f'VPC {number}: storage membership changed')
        all_members.append({s['id'] for s in members})
        rows.append((number, vpc, cluster, members))
    require(not all_members[0] & all_members[1], 'Storage belongs to both Server Clusters')
    print('Netris · Storage membership\n')
    for number, vpc, cluster, members in rows:
        print(f'VPC {number}      {vpc["name"]}')
        print(f'VNI        {vpc["vni"]}     Cluster  {cluster["id"]} · {cluster["state"]}')
        print('Storage    ' + (', '.join(s['name'] for s in members) or 'None') + '\n')
    print('Netris configuration   PASS', flush=True)


def route_policy(config, networks, rt_asn):
    """Inspect FRR's applied VRF blocks, rather than the saved intent snippets."""
    rows = []
    for network in networks:
        vrf = 'Vrf_' + str(network['netrisVpc'])
        vni = network['vni']
        require(re.search(r'(?m)^vrf ' + re.escape(vrf) + r'\n(?: .*\n)*? vni '
                          + str(vni) + r'\s*$', config) is not None,
                f'{vrf}: applied VNI differs from the controllers')
        match = re.search(r'(?m)^router bgp (\d+) vrf ' + re.escape(vrf)
                          + r'\n((?:[ ].*\n|!\n)*)', config + '\n')
        require(match is not None, vrf + ': BGP policy missing')
        imports = set(re.findall(r'(?m)^\s+route-target import (?:evpn )?(\S+)\s*$',
                                 match[2]))
        exports = set(re.findall(r'(?m)^\s+route-target export (?:evpn )?(\S+)\s*$',
                                 match[2]))
        own = f'{rt_asn}:{vni}'
        require(own in imports and own in exports, vrf + ': NICo route target missing')
        other = {f'{asn}:{n["vni"]}' for n in networks if n['vni'] != vni
                 for asn in (0, rt_asn)}
        require(not (imports | exports) & other, vrf + ': cross-VPC route target present')
        rows.append((vrf, vni, imports, exports))
    return rows


def command(argv):
    return subprocess.check_output(argv, text=True, timeout=30)


def fabric_configuration(networks, rt_asn):
    config = command(['vtysh', '-c', 'show running-config'])
    rows = route_policy(config, networks, rt_asn)
    print('ToR 2 · Applied EVPN policy\n')
    for vrf, vni, imports, exports in rows:
        print(f'{vrf}     VNI {vni}')
        print('Import    ' + ', '.join(sorted(imports)))
        print('Export    ' + ', '.join(sorted(exports)) + '\n')
    print('Route-target isolation   PASS', flush=True)


def storage_configuration(networks, storage=1):
    server = networks[storage - 1]['storageAddress']
    addresses = json.loads(command(['ip', '-j', 'address']))
    interfaces = [i for i in addresses
                  if any(a.get('local') == server for a in i.get('addr_info', []))]
    require(len(interfaces) == 1, 'Expected storage address is missing or ambiguous')
    exports = command(['exportfs', '-v'])
    # exportfs wraps options onto a following line on some nfs-utils versions.
    section = re.search(r'(?m)^/srv/nfs/vpc\s+([\s\S]*?)(?=^/|\Z)', exports)
    require(section is not None, 'Export /srv/nfs/vpc is missing')
    clients = re.findall(r'(\S+)\s*\(([^)]*)\)', section[1])
    for n in networks:
        source = ipaddress.ip_network(n['cidr']).network_address + 1
        allowed = False
        for client, options in clients:
            flags = set(options.split(','))
            if 'rw' not in flags or 'root_squash' not in flags:
                continue
            if client in ('*', '<world>'):
                allowed = True
            else:
                try:
                    allowed |= source in ipaddress.ip_network(client)
                except ValueError:
                    pass
        require(allowed, f'NFS export does not allow host {source} with rw,root_squash')
    print(networks[storage - 1]['storageLabel'] + ' · NFS export\n')
    print(f'Address    {server}     MTU {interfaces[0]["mtu"]}')
    print('Export     /srv/nfs/vpc')
    print('Clients    ' + ', '.join(client for client, _ in clients))
    print('Access     rw,root_squash\n')
    print('Storage configuration   PASS', flush=True)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('mode', choices=['nico', 'netris', 'fabric', 'storage'])
    p.add_argument('--networks', type=json.loads, required=True)
    p.add_argument('--rt-asn', type=int, default=4266030000)
    p.add_argument('--storage', type=int, choices=(1, 2), default=1)
    args = p.parse_args()
    if args.mode == 'nico':
        nico_configuration(nico_get(), args.networks)
    elif args.mode == 'netris':
        netris_configuration(netris_get(), args.networks)
    elif args.mode == 'fabric':
        fabric_configuration(args.networks, args.rt_asn)
    else:
        storage_configuration(args.networks, args.storage)


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        # Request/response bodies and credential-bearing objects stay private.
        detail = str(error) if isinstance(error, RuntimeError) else type(error).__name__
        print('Configuration check failed: ' + detail, file=sys.stderr)
        raise SystemExit(1)
