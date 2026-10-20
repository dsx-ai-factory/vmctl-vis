#!/usr/bin/env python3
"""Live, read-only controller summaries for the retained NICo/Netris lab.

Authentication is read from private guest-local files and never printed.
"""
import argparse
import http.cookiejar
import json
from pathlib import Path
import ssl
import sys
import urllib.parse
import urllib.request

def read_json(opener, url, *, payload=None, headers=None):
    request = urllib.request.Request(url, data=payload, headers=headers or {})
    with opener.open(request, timeout=90) as response:
        return json.load(response)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('controller', choices=['nico', 'netris'])
    parser.add_argument('tenant', type=int, choices=[1, 2])
    parser.add_argument('--network', type=json.loads, required=True)
    args = parser.parse_args()
    network = args.network
    print(f'{args.controller.upper()}   |   VPC {args.tenant}   |   Checking allocation…', flush=True)
    if args.controller == 'nico':
        # Read the installed realm definition in the controller guest. No demo
        # helper, credential file, or host-side preparatory command is needed.
        text = Path('/opt/nico/helm-prereqs/keycloak/realm-configmap.yaml').read_text()
        # The installed ConfigMap embeds a JSON realm as a YAML block scalar.
        realm, _ = json.JSONDecoder().raw_decode(text[text.index('{'):])
        clients = [c for c in realm.get('clients', [])
                   if c.get('clientId') == 'ncx-service' and c.get('secret')]
        secrets = {client['secret'] for client in clients}
        if len(secrets) != 1:
            raise RuntimeError('Cannot resolve ncx-service in the installed Keycloak realm')
        grant = urllib.parse.urlencode({'grant_type': 'client_credentials',
            'client_id': 'ncx-service', 'client_secret': secrets.pop()})
        opener = urllib.request.build_opener()
        token = read_json(opener,
            'http://127.0.0.1:30082/realms/nico/protocol/openid-connect/token',
            payload=grant.encode(),
            headers={'Content-Type': 'application/x-www-form-urlencoded'})['access_token']
        headers = {'Authorization': 'Bearer ' + token}
        base = 'http://127.0.0.1:30083/v2/org/ncx/nico/'
        vpc = read_json(opener, base + 'vpc/' + network['nicoVpc'], headers=headers)
        instance = read_json(opener, base + 'instance/' + network['instance'], headers=headers)
        prefix = read_json(opener, base + 'vpc-prefix/' + network['prefix'], headers=headers)
        if (vpc['status'] != 'Ready' or instance['status'] != 'Ready'
                or vpc['vni'] != network['vni'] or instance['vpcId'] != vpc['id']
                or prefix['prefix'] != network['cidr']):
            raise RuntimeError('NICo allocation differs from the prepared scenario')
        print(f"NICo   |   Compute Host {args.tenant}")
        print(f"VPC    {vpc['name']}")
        print(f"VNI    {vpc['vni']}     Prefix   {prefix['prefix']}")
        print(f"VPC    {vpc['status']}     Instance   {instance['status']}")
    else:
        state = Path('/var/lib/netris-bootstrap')
        opener = urllib.request.build_opener(
            urllib.request.HTTPSHandler(context=ssl._create_unverified_context()),
            urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
        headers = {'Host': (state / 'hostname').read_text().strip(), 'Content-Type': 'application/json'}
        base = 'https://127.0.0.1'
        read_json(opener, base + '/api/auth', headers=headers,
            payload=json.dumps({'user': 'netris', 'password': (state / 'admin-password').read_text().strip(),
                                'auth_scheme_id': 1}).encode())
        def get(path):
            result = read_json(opener, base + path, headers=headers)
            if result.get('isSuccess') is not True:
                raise RuntimeError('Netris rejected the inventory request')
            return result['data']
        vpcs = get('/api/v2/vpc')
        clusters = get('/api/v2/server-cluster')
        vpc = next(v for v in vpcs if v['id'] == network['netrisVpc'])
        cluster = next(c for c in clusters if c['id'] == network['cluster'])
        servers = cluster.get('servers', [])
        if (vpc['vni'] != network['vni'] or cluster['vpc']['id'] != vpc['id']
                or cluster['state'] != 'active' or len(servers) != 1
                or servers[0]['name'] != network['storageName']):
            raise RuntimeError('Netris storage membership differs from the prepared scenario')
        print(f"Netris   |   VPC {args.tenant}")
        print(f"VPC      {vpc['name']}")
        print(f"VNI      {vpc['vni']}     Cluster   {cluster['status']['label']}")
        print(f"Storage  {servers[0]['name']}")
        print(f"NFS      {network['storageAddress']}:/srv/nfs/vpc")


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        # HTTP bodies and credential-bearing request objects must stay private.
        detail = str(error) if isinstance(error, RuntimeError) else type(error).__name__
        print(f'Controller check failed: {detail}', file=sys.stderr)
        raise SystemExit(1)
