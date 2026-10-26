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

    def slide(title, body, seconds):
        add('slide', {'title': title, 'body': body})
        hold(seconds)

    def hold(seconds=5):
        add('hold', f'{seconds}s')

    def graph(host=None):
        add('view.deselect', {})
        if host is not None:
            resources = [
                {'kind': 'vm', 'name': 'nico-netris-demo-' + name}
                for name in (f'host-{host}', f'dpu-{host}', 'tor1', 'tor2', 'storage-2')
            ]
            resources += [{'kind': 'device', 'name': f'mlx5nic-{host}'}]
            resources += [
                {'kind': 'network', 'name': name}
                for name in (f'dpu{host}-a', f'dpu{host}-b', 'tor-link', 'storage-2')
            ]
            add('view.select', {'resources': resources, 'others': 'hide'}, f'focus-host{host}-request')
        add('view.fit', {})
        add('panel.maximize', 'topology')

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
        add('terminal.expect', {'terminal': alias, 'contains': text, 'source': 'command'})

    def shot(name):
        add('screenshot', name + '.png')

    host_ips = [str(ipaddress.ip_network(n['cidr']).network_address + 1) for n in networks]

    def traffic(vni, host):
        add('network.show', {'capture': 'traffic', 'color_by': 'vni', 'filter': {
            'vni': vni, 'protocol': 'TCP', 'search': networks[0]['storageAddress'] + ' ' + host_ips[host - 1],
            'include_related': True}})

    def snapshot(name):
        add('network.snapshot', {'capture': 'traffic', 'name': name})

    server = networks[0]['storageAddress']
    vni1, vni2 = (network['vni'] for network in networks)
    path1 = 'Host 1 → DPU 1 → ToR 1 → ToR 2 → Storage 2'
    path2 = 'Host 2 → DPU 2 → ToR 1 → ToR 2 → Storage 2'
    add('wait', {'resource': {'kind': 'vm', 'name': 'nico-netris-demo-host-1'},
                 'state': 'running'}, 'lab-ready', '2m')
    for name, alias in [('nico', 'nico'), ('netris', 'netris'), ('host-1', 'host1'), ('host-2', 'host2')]:
        terminal(name, alias)
    script('host1', 'inspect.py', 'no-legacy-readers')
    expect('host1', 'Legacy NFS readers   NONE')
    script('nico', 'nico-both.py', 'nico-allocations')
    script('netris', 'netris-1.py', 'netris-storage')
    # Prepare both commands inside their scenario terminals before recording.
    # Neither starts test traffic until its explicit terminal.send below.
    script('host1', 'nfs-traffic.py', 'prepare-host1-readers', wait=False)
    expect('host1', 'Traffic       READY')
    script('host2', 'nfs-2-deny.py', 'prepare-host2-requests', wait=False)
    expect('host2', 'Traffic       READY')
    add('network.capture.start', {'as': 'traffic'}, 'capture-ready', '2m')
    traffic(vni1, 1)
    graph()
    # Wait for the full graph to render before the first video frame.
    shot('00-full-graph-ready')
    add('slide', {
        'title': 'Storage access across two VPCs',
        'body': (
            'A VPC is an isolated virtual network, identified here by its VNI.\n'
            f'VNI {vni1}: Host 1 + Storage 2     |     VNI {vni2}: Host 2\n\n'
            'Configured before this demo:\n'
            'NICo assigns compute. Netris attaches storage.\n'
            'Each VPC uses the same VNI in both controllers.\n\n'
            '1. Same VPC: Host 1 reads Storage 2. Expected: succeeds.\n'
            '2. Different VPC: Host 2 connects to Storage 2. Expected: blocked.'
        ),
    }, 'intro')
    add('recording.start', {}, 'begin-recording')
    # Leave room for startup and step pacing within the five-second intro.
    hold(4)
    chapter('Storage access', f'Host 1 + Storage 2: VNI {vni1}    |    Host 2: VNI {vni2}')
    hold(2)

    chapter('1 / 2 · Host 1 reads Storage 2', path1)
    graph(1)
    snapshot('before-host1-reads')
    add('terminal.send', {'terminal': 'host1', 'text': 'start\r', 'focus': False}, 'start-host1-stream')
    expect('host1', 'NFS reads     RUNNING')
    add('network.expect', {'capture': 'traffic', 'since': 'before-host1-reads', 'vni': vni1, 'source_ip': server,
                          'destination_ip': host_ips[0], 'min_packets': 100}, 'storage-response-observed', '15s')
    hold(8)
    snapshot('during-host1-reads')
    shot('01-host1-read-stream')
    add('terminal.wait', 'host1', timeout='90s')
    expect('host1', 'NFS reads     PASS')
    expect('host1', 'Test I/O      STOPPED')
    expect('host1', 'Test mount    REMOVED')
    snapshot('host1-finished')
    add('panel.restore', {})
    add('terminal.send', {'terminal': 'host1', 'text': ''})
    chapter('1 / 2 · Host 1 reads Storage 2: succeeded', path1)
    hold(4)
    shot('02-host1-pass')

    slide('Now test the VPC boundary',
          f'Host 2 is in VNI {vni2}. Storage 2 is in VNI {vni1}.\n\n'
          'Host 2 will try to connect to the same storage.\n'
          'Expected: no successful connection or NFS mount.', 7)
    traffic([vni1, vni2], 2)
    graph(2)
    snapshot('before-host2-attempts')
    chapter('2 / 2 · Host 2 tries to connect to Storage 2', path2)
    add('terminal.send', {'terminal': 'host2', 'text': 'start\r', 'focus': False}, 'start-host2-burst')
    expect('host2', 'TCP probes    RUNNING')
    add('network.expect', {'capture': 'traffic', 'since': 'before-host2-attempts', 'network': 'tor-link', 'vni': vni2,
                          'source_ip': host_ips[1], 'destination_ip': server,
                          'destination_port': 2049, 'min_packets': 100}, 'host2-attempts-observed', '15s')
    hold(8)
    snapshot('during-host2-attempts')
    shot('03-host2-request-stream')
    add('terminal.wait', 'host2', timeout='60s')
    expect('host2', 'Cross-VPC isolation   PASS')
    expect('host2', 'Test I/O      STOPPED')
    expect('host2', 'Test mount    REMOVED')
    snapshot('host2-finished')
    add('panel.restore', {})
    add('terminal.send', {'terminal': 'host2', 'text': ''})
    chapter('2 / 2 · Host 2 → Storage 2: blocked',
            'Host 2 → DPU 2 → ToR 1 → ToR 2 · Storage 2 not reached')
    hold(6)
    shot('04-isolation-pass')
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
    for host, expect, filename in [(1, 'allow', 'nfs-traffic.py'), (2, 'deny', 'nfs-2-deny.py')]:
        argv = ['nfs.py', expect, '--host', str(host), '--server', networks[0]['storageAddress'],
                '--cidr', networks[host - 1]['cidr'], '--seconds', '20', '--wait-for-start',
                '--source', str(ipaddress.ip_network(networks[host - 1]['cidr']).network_address + 1)]
        (scripts / filename).write_text('import sys\nsys.argv = ' + repr(argv)
            + '\n' + (HERE / 'nfs.py').read_text())
    for name, paused, test in [('scenario.yaml', False, False), ('live.yaml', True, False), ('check.yaml', False, True)]:
        (args.output / name).write_text(json.dumps(scenario('source.yaml', networks, paused, test), indent=2) + '\n')
    print('Built ' + str(args.output / 'scenario.yaml'))


if __name__ == '__main__':
    main()
