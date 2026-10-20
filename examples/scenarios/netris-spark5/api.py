#!/usr/bin/env python3
"""Visible curl/jq proof points; credentials are private, responses are live."""
import argparse
import json
import os
from pathlib import Path
import shlex
import signal
import subprocess
import sys
import tempfile
import urllib.request

import configuration

NICO = 'http://127.0.0.1:30083/v2/org/ncx/nico'
NETRIS = 'https://127.0.0.1/api/v2'
LABELS = {
    'nico-vpcs': 'NICo VPC API',
    'nico-instances': 'NICo instance API',
    'nico-prefixes': 'NICo prefix API',
    'netris-vpcs': 'Netris VPC API',
    'netris-clusters': 'Netris Server Cluster API',
}


def queries(networks):
    """Keep the displayed shell source identical to the executed source."""
    def select(field):
        return 'select(' + ' or '.join('.id == ' + json.dumps(n[field]) for n in networks) + ')'

    def query(url, selection, fields, envelope=False):
        array = f'[.[] | {selection} | {{{fields}}}]'
        if envelope:
            array = '{isSuccess, data: [.data[] | ' + selection + ' | {' + fields + '}]}'
        # Multiple source lines keep URLs and jq projections readable in the terminal.
        return (f'curl -qfsS --config "$CURL_AUTH" \\\n  {shlex.quote(url)} \\\n'
                f'  | jq -e {shlex.quote(array)}\n')

    return {
        'nico-vpcs': query(NICO + '/vpc?pageSize=100', select('nicoVpc'), 'id, name, vni, status'),
        'nico-instances': query(NICO + '/instance?pageSize=100', select('instance'),
                                'id, name, vpcId, status'),
        'nico-prefixes': query(NICO + '/vpc-prefix?pageSize=100', select('prefix'),
                               'name, vpcId, prefix, status'),
        'netris-vpcs': query(NETRIS + '/vpc', select('netrisVpc'), 'id, name, vni', True),
        'netris-clusters': query(NETRIS + '/server-cluster', select('cluster'),
            'id, name, vpcId: .vpc.id, state,\n'
            '      servers: [(.servers // [])[] | {name, shared}]', True),
    }


def curl_auth(mode, directory):
    """Create a per-command curl config; never put a credential in shell source."""
    lines = ['max-time = 90', 'connect-timeout = 10', 'noproxy = "*"']
    if mode.startswith('nico-'):
        _, headers = configuration.nico_session()
    else:
        _, headers, cookies = configuration.netris_session()
        # urllib scopes the ingress cookies to the loopback URL. curl instead
        # matches a cookie file against the custom Host header. Ask the existing
        # jar for this URL's Cookie header, then pass it privately to curl.
        request = urllib.request.Request(NETRIS + '/vpc', headers=headers)
        cookies.add_cookie_header(request)
        cookie = request.get_header('Cookie')
        configuration.require(bool(cookie), 'Netris authentication returned no session cookie')
        headers = dict(headers, Cookie=cookie)
        lines.append('insecure')
    for name, value in headers.items():
        configuration.require(not any(c in value for c in '\r\n\0'), 'Invalid authentication header')
        lines.append('header = ' + json.dumps(name + ': ' + value))
    path = directory / 'curl.conf'
    path.write_text('\n'.join(lines) + '\n')
    path.chmod(0o600)
    return path


def run_query(source, auth):
    # bash -v prints its input before execution, without expanding tokens or
    # cookies. Do not replace it with xtrace (-x), which expands secret values.
    environment = dict(os.environ, CURL_AUTH=str(auth))
    for name in ('BASH_ENV', 'ENV', 'SHELLOPTS', 'BASHOPTS', 'BASH_XTRACEFD'):
        environment.pop(name, None)
    with tempfile.TemporaryFile(mode='w+') as output:
        child = subprocess.Popen(
            ['bash', '--noprofile', '--norc', '-v', '-o', 'pipefail', '-c', source],
            env=environment, stdout=output, start_new_session=True)
        try:
            status = child.wait(timeout=100)
        finally:
            if child.poll() is None:
                os.killpg(child.pid, signal.SIGTERM)
                try:
                    child.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    os.killpg(child.pid, signal.SIGKILL)
                    child.wait(timeout=3)
        output.seek(0)
        response = output.read(256 * 1024 + 1)
    configuration.require(len(response) <= 256 * 1024, 'API response exceeds 256 KiB')
    print(response, end='', flush=True)
    configuration.require(status == 0, 'API command failed; check the curl or jq error')
    try:
        return json.loads(response)
    except ValueError:
        raise RuntimeError('API command returned invalid JSON') from None


def validate_response(mode, response, networks):
    require = configuration.require
    if mode.startswith('netris-'):
        require(isinstance(response, dict) and response.get('isSuccess') is True,
                'Netris API rejected the request')
        response = response.get('data')
    require(isinstance(response, list) and len(response) == 2, 'Expected both demo resources in the API response')
    for network in networks:
        key = {'nico-vpcs': 'nicoVpc', 'nico-instances': 'instance',
               'netris-vpcs': 'netrisVpc', 'netris-clusters': 'cluster'}.get(mode)
        rows = [r for r in response if (r.get('id') == network[key] if key
                                       else r.get('prefix') == network['cidr'])]
        require(len(rows) == 1, 'API response is missing an expected demo resource')
        row = rows[0]
        if mode.startswith('nico-'):
            require(row.get('status') == 'Ready', 'NICo resource is not Ready')
        if mode.endswith('-vpcs'):
            require(row.get('vni') == network['vni'], 'API VNI differs from the verified mapping')
        elif mode.startswith('nico-'):
            require(row.get('vpcId') == network['nicoVpc'], 'NICo resource belongs to another VPC')
        else:
            require(row.get('vpcId') == network['netrisVpc'] and row.get('state') == 'active',
                    'Netris cluster is not active in the expected VPC')
            members = row.get('servers')
            expected = network.get('storageName')
            require(isinstance(members, list) and len(members) == (1 if expected else 0)
                    and {s.get('name') for s in members} == ({expected} if expected else set())
                    and all(s.get('shared') is not True for s in members),
                    'Netris storage membership differs from the verified mapping')


def interrupted(signum, frame):
    raise InterruptedError('API command interrupted')


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('mode', choices=LABELS)
    p.add_argument('--networks', type=json.loads, required=True)
    args = p.parse_args()
    for sig in (signal.SIGHUP, signal.SIGINT, signal.SIGTERM):
        signal.signal(sig, interrupted)
    with tempfile.TemporaryDirectory(prefix='vmctl-viz-api-') as temporary:
        directory = Path(temporary)
        auth = curl_auth(args.mode, directory)
        response = run_query(queries(args.networks)[args.mode], auth)
        validate_response(args.mode, response, args.networks)
    print('\n' + LABELS[args.mode] + '   PASS', flush=True)


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        detail = str(error) if isinstance(error, RuntimeError) else type(error).__name__
        print('API check failed: ' + detail, file=sys.stderr)
        raise SystemExit(1)
