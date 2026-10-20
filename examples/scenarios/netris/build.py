#!/usr/bin/env python3
"""Build local scenario artifacts. All live operations run through vmctl-viz."""
import argparse
import json
import ipaddress
from pathlib import Path
import shutil

HERE = Path(__file__).resolve().parent


def scenario(source, networks, start_paused=False, test=False):
    steps = []

    def add(action, value, name=None, timeout=None):
        step = {action: value}
        if name:
            step['id'] = name
        if timeout:
            step['timeout'] = timeout
        steps.append(step)

    def chapter(title, subtitle):
        add('chapter', {'title': title, 'subtitle': subtitle})

    def hold(seconds=5):
        add('hold', f'{seconds}s')

    def fit(*names, devices=()):
        add('view.deselect', {})
        add('view.fit', {'resources': [
            {'kind': 'vm', 'name': 'nico-netris-demo-' + name} for name in names]
            + [{'kind': 'device', 'name': name} for name in devices]})

    def terminal(name, alias):
        add('terminal.open', {'resource': {'kind': 'vm', 'name': 'nico-netris-demo-' + name},
                             'as': alias}, timeout='2m')
        # Wait for the PTY to apply echo settings before sending script bytes.
        add('terminal.run', {'terminal': alias, 'command': 'stty -echo'}, 'terminal-ready-' + alias)
        add('terminal.send', {'terminal': alias, 'text': "PS1='$ '; PS2='';\r"})

    def script(alias, filename, name, wait=True):
        add('terminal.run', {'terminal': alias, 'file': 'scripts/' + filename,
                            'interpreter': ['sudo', 'python3', '-c'], 'wait': wait}, name, '2m')

    def expect(alias, text):
        add('terminal.expect', {'terminal': alias, 'contains': text})

    def shot(name):
        add('screenshot', name + '.png')

    host_ips = [str(ipaddress.ip_network(n['cidr']).network_address + 1) for n in networks]

    def traffic(vni, host):
        add('network.show', {'capture': 'traffic', 'color_by': 'vni', 'filter': {
            'vni': vni, 'protocol': 'TCP', 'search': networks[0]['storageAddress'] + ' ' + host_ips[host - 1],
            'include_related': True}})

    def snapshot(name):
        add('network.snapshot', {'capture': 'traffic', 'name': name})

    path = ['host-1', 'dpu-1', 'tor1', 'tor2', 'storage-2']
    both = ['host-1', 'dpu-1', 'host-2', 'dpu-2', 'tor1', 'tor2', 'storage-2']
    server = networks[0]['storageAddress']
    vni1, vni2 = (network['vni'] for network in networks)
    add('wait', {'resource': {'kind': 'vm', 'name': 'nico-netris-demo-host-1'},
                 'state': 'running'}, 'lab-ready', '2m')
    for name, alias in [('nico', 'nico'), ('netris', 'netris'), ('host-1', 'host1'), ('host-2', 'host2')]:
        terminal(name, alias)
    script('host1', 'inspect.py', 'no-legacy-readers')
    expect('host1', 'Legacy NFS readers   NONE')
    chapter('VPC-isolated NFS', f'Host 1 · VNI {vni1}    |    Host 2 · VNI {vni2}    |    storage-2 · {server}')
    add('panel.maximize', 'topology')
    fit(*both)
    add('recording.start', {}, 'begin-recording')
    hold(4)
    shot('01-two-vpcs')

    chapter('Existing allocations', 'NICo · two Ready compute instances')
    add('panel.restore', {})
    script('nico', 'nico-both.py', 'nico-allocations')
    hold(4)
    chapter('Storage attachment', f'Netris · storage-2 → VNI {vni1}')
    script('netris', 'netris-1.py', 'netris-storage')
    hold(4)
    shot('02-storage-attachment')

    chapter('1 / 3 · Same-VPC access', f'Host 1 → storage-2 · VNI {vni1} · mount, write, fsync, read')
    add('network.capture.start', {'as': 'traffic'}, 'capture-ready', '2m')
    script('host1', 'nfs-traffic.py', 'host1-live-nfs', wait=False)
    expect('host1', 'NFS mount     READY')
    traffic(vni1, 1)
    hold(3)
    add('network.expect', {'capture': 'traffic', 'vni': vni1, 'destination_ip': server,
                          'destination_port': 2049, 'min_packets': 1}, 'tagged-nfs-packets', '30s')
    add('panel.maximize', 'topology')
    fit(*path)
    hold(7)
    shot('03-vni-traffic')
    add('terminal.wait', 'host1', timeout='2m')
    expect('host1', 'Write + fsync + read   PASS')
    expect('host1', 'Demo I/O      STOPPED')
    expect('host1', 'Demo mount    REMOVED')
    snapshot('host1-finished')
    add('panel.restore', {})
    add('panel.open', 'terminal')
    chapter('1 / 3 · Read/write PASS', 'Host 1 · checksum verified · I/O stopped · temporary mount removed')
    hold(6)
    shot('04-host1-pass')

    chapter('2 / 3 · Cross-VPC attempts', f'Host 2 · VNI {vni2} → storage-2 · VNI {vni1} · four TCP connection attempts')
    traffic([vni1, vni2], 2)
    fit('host-2', 'dpu-2', 'tor1', 'tor2', 'storage-2', devices=('mlx5nic-2',))
    snapshot('before-host2-attempts')
    script('host2', 'nfs-2-deny.py', 'host2-isolation', wait=False)
    expect('host2', 'NFS TCP attempt 1/4   CONNECTING')
    add('network.expect', {'capture': 'traffic', 'network': 'tor-link', 'vni': vni2,
                          'source_ip': host_ips[1], 'destination_ip': server,
                          'destination_port': 2049, 'min_packets': 1}, 'host2-attempt-observed', '15s')
    add('panel.maximize', 'topology')
    fit('host-2', 'dpu-2', 'tor1', 'tor2', 'storage-2', devices=('mlx5nic-2',))
    hold(8)
    snapshot('during-host2-attempts')
    shot('05-host2-attempt')
    add('terminal.wait', 'host2', timeout='60s')
    expect('host2', 'Cross-VPC isolation   PASS')
    snapshot('host2-finished')
    add('panel.restore', {})
    add('panel.open', 'terminal')
    chapter('2 / 3 · Cross-VPC BLOCKED', 'Host 2 · gateway reachable · NFS connection and mount blocked')
    hold(6)
    shot('05-host2-blocked')

    chapter('3 / 3 · Storage availability', f'Host 1 → storage-2 · VNI {vni1} · fresh mount and read/write recheck')
    traffic(vni1, 1)
    script('host1', 'nfs-1-allow.py', 'host1-recheck')
    expect('host1', 'Write + fsync + read   PASS')
    expect('host1', 'Demo mount    REMOVED')
    chapter('NFS isolation · PASS', 'Host 1: read/write PASS    |    Host 2: BLOCKED    |    Host 1 recheck: PASS')
    hold(8)
    shot('06-isolation-pass')
    # Keep the final evidence visible while scenario-owned sessions are released.
    add('network.capture.stop', 'traffic')
    return {'version': 1, 'name': 'netris-vpc-storage-isolation', 'source': source,
        'presentation': {'viewport': [2560, 1440], 'fullscreen': True,
                         'bottom_height': 0.42, 'scale': 1.5, 'theme': 'dark',
                         'pacing': 'test' if test else 'demo', 'start_paused': start_paused},
        'recording': {'enabled': not test, 'auto_start': False, 'capture_fps': 60, 'fps': 30, 'output': 'recordings'},
        'defaults': {'timeout': '60s', 'terminal_clear': True}, 'steps': steps}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--source', type=Path, required=True)
    p.add_argument('--networks', type=Path, default=HERE / 'networks.json',
                   help='Verified lab mapping (default: checked-in networks.json)')
    p.add_argument('--output', type=Path, default=HERE / 'output',
                   help='Generated scenario directory (default: ignored output/ beside this script)')
    args = p.parse_args()
    networks = json.loads(args.networks.read_text())
    args.output.mkdir(parents=True, exist_ok=True)
    scripts = args.output / 'scripts'
    scripts.mkdir(exist_ok=True)
    (scripts / 'inspect.py').write_text('import sys\nsys.argv = ["inspect.py", "--require-no-legacy-readers"]\n'
        + (HERE / 'inspect.py').read_text())
    if args.source.resolve() != (args.output / 'source.yaml').resolve():
        shutil.copyfile(args.source, args.output / 'source.yaml')
    nico_scripts = []
    for controller, tenant in [('netris', 1), ('nico', 1), ('nico', 2)]:
        argv = ['controller.py', controller, str(tenant), '--network', json.dumps(networks[tenant - 1])]
        script = 'import sys\nsys.argv = ' + repr(argv) + '\n' + (HERE / 'controller.py').read_text()
        (scripts / f'{controller}-{tenant}.py').write_text(script)
        if controller == 'nico':
            nico_scripts.append(script)
    (scripts / 'nico-both.py').write_text('\n'.join(nico_scripts))
    for host, expect, filename, cycles in [(1, 'allow', 'nfs-1-allow.py', 3),
            (2, 'deny', 'nfs-2-deny.py', 3), (1, 'allow', 'nfs-traffic.py', 16)]:
        argv = ['nfs.py', expect, '--host', str(host), '--server', networks[0]['storageAddress'],
                '--cidr', networks[host - 1]['cidr'], '--cycles', str(cycles),
                '--source', str(ipaddress.ip_network(networks[host - 1]['cidr']).network_address + 1)]
        if expect == 'deny':
            argv.extend(['--attempts', '4'])
        (scripts / filename).write_text('import sys\nsys.argv = ' + repr(argv)
            + '\n' + (HERE / 'nfs.py').read_text())
    for name, paused, test in [('scenario.yaml', False, False), ('live.yaml', True, False), ('check.yaml', False, True)]:
        (args.output / name).write_text(json.dumps(scenario('source.yaml', networks, paused, test), indent=2) + '\n')
    print('Built ' + str(args.output / 'scenario.yaml'))


if __name__ == '__main__':
    main()
