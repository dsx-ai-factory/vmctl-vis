#!/usr/bin/env python3
"""Build standalone guest scripts and Spark5 launchers. Does not access the lab."""
import argparse
import hashlib
import json
from pathlib import Path
import shlex

from build import validate

HERE = Path(__file__).resolve().parent
SHARED = HERE.parent / 'netris'
# name, target VM suffix, module, arguments, effect
COMMANDS = [
    ('host1-storage1-mount', 'host-1', 'manual_traffic', ['mount', '--host', '1'], 'Mount Storage 1; retain the mount for repeat reads'),
    ('host1-storage1-read', 'host-1', 'manual_traffic', ['read', '--host', '1'], 'Mount if needed; three readers for 30 seconds'),
    ('host1-storage1-unmount', 'host-1', 'manual_traffic', ['unmount', '--host', '1'], 'Remove only the mount created by these scripts'),
    ('host2-storage1-probe', 'host-2', 'manual_traffic', ['probe', '--host', '2'], '32 concurrent TCP probes for 30 seconds; expect blocked'),
    ('host2-storage1-mount-test', 'host-2', 'manual_traffic', ['mount-test', '--host', '2'], 'Attempt a fresh NFS mount; expect blocked; clean up'),
    ('nico-vpcs', 'nico', 'api', ['nico-vpcs'], 'GET the two demo VPCs'),
    ('nico-instances', 'nico', 'api', ['nico-instances'], 'GET the two host instances'),
    ('nico-prefixes', 'nico', 'api', ['nico-prefixes'], 'GET the two VPC prefixes'),
    ('nico-configure-host1', 'nico', 'configure', ['nico-host1'], 'PATCH Host 1 with its verified VPC interface binding'),
    ('nico-configure-host2', 'nico', 'configure', ['nico-host2'], 'PATCH Host 2 with its verified VPC interface binding'),
    ('nico-wait-ready', 'nico', 'configure', ['nico-ready'], 'Wait for both NICo instances to become Ready'),
    ('nico-check', 'nico', 'configuration', ['nico'], 'Check NICo VPCs, prefixes, and host readiness'),
    ('netris-vpcs', 'netris', 'api', ['netris-vpcs'], 'GET the two demo VPCs'),
    ('netris-clusters', 'netris', 'api', ['netris-clusters'], 'GET storage-cluster membership'),
    ('netris-configure-storage1', 'netris', 'configure', ['netris-storage'], 'PUT the verified Storage 1 cluster membership'),
    ('netris-check', 'netris', 'configuration', ['netris'], 'Check Netris VPCs and storage membership'),
    ('storage1-check', 'storage', 'configuration', ['storage', '--storage', '1'], 'Check Storage 1 address and NFS export'),
    ('fabric-check', 'tor2', 'configuration', ['fabric'], 'Check applied VNIs and route-target isolation'),
]


def module(name, path):
    source = path.read_text()
    # Triple single quotes keep bundled code readable when viewing/copying scripts.
    assert "'''" not in source
    return (f'{name} = types.ModuleType({name!r})\n'
            f'sys.modules[{name!r}] = {name}\n'
            f'exec(compile(r\'\'\'\n{source}\n\'\'\', {path.name!r}, "exec"), {name}.__dict__)\n\n')


def build(output, networks):
    validate(networks)
    output.mkdir(parents=True, exist_ok=True)
    for name in ('vm', 'spark5'):
        (output / name).mkdir(exist_ok=True)
    records = []
    for name, suffix, entry, arguments, effect in COMMANDS:
        vm = 'nico-netris-demo-' + suffix
        argv = list(arguments)
        modules = ['nfs', 'manual_traffic'] if entry == 'manual_traffic' else ['configuration']
        if entry in ('api', 'configure'):
            modules.append('api')
        if entry == 'configure':
            modules.append('configure')
        if entry != 'manual_traffic':
            argv += ['--networks', json.dumps(networks)]
        body = 'import sys, types\n'
        for name_ in modules:
            body += module(name_, (SHARED if name_ == 'nfs' else HERE) / (name_ + '.py'))
        body += ('try:\n' + f'    {entry}.main()\n'
                 'except Exception as error:\n'
                 '    detail = str(error) if isinstance(error, RuntimeError) else type(error).__name__\n'
                 '    print("Command failed: " + detail, file=sys.stderr)\n'
                 '    raise SystemExit(1)\n')
        guest_name = vm + '--' + name + '.sh'
        guest = ('#!/usr/bin/env bash\n' + f'# VM: {vm}\n# {effect}.\n'
                 '# Copy this entire file into the VM terminal, or run it with bash.\n'
                 'sudo -n python3 - ' + shlex.join(argv) + ' "$@" <<\'VMCTL_DEMO_PY\'\n'
                 + body + 'VMCTL_DEMO_PY\n')
        launcher = ('#!/usr/bin/env bash\nset -euo pipefail\n'
                    'script_dir=$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)\n'
                    f'exec /usr/local/bin/vm shell {shlex.quote(vm)} -- bash -s -- "$@" '
                    f'< "$script_dir/../vm/{guest_name}"\n')
        for path, content in ((output / 'vm' / guest_name, guest), (output / 'spark5' / (name + '.sh'), launcher)):
            path.write_text(content)
            path.chmod(0o755)
        records.append({'name': name, 'vm': vm, 'guest_script': 'vm/' + guest_name,
                        'launcher': 'spark5/' + name + '.sh', 'effect': effect})
    lines = ['# Spark5 Netris demo commands', '',
        '`vm/`: self-contained scripts to copy and paste into the named VM terminal.',
        '`spark5/`: executable launchers that send the matching script through `vm shell`.', '',
        'Inside each VM, scripts are installed in `~/netris-demo/bin`:', '',
        '```bash', 'source ~/netris-demo/env.sh', 'demo-help', '```', '',
        'New interactive Bash terminals load the environment automatically.',
        'The VM user\'s Bash history includes setup, help, and its runnable commands.', '',
        'On Spark5:', '', '```bash', 'cd /home/dt-admin/netris-demo/spark5',
        './host1-storage1-read.sh', './host1-storage1-unmount.sh',
        './host2-storage1-probe.sh', './host2-storage1-mount-test.sh', '```', '',
        'In the web viewer, open `nico-netris-demo` and start Network capture before traffic.',
        'Host 1 is `10.123.0.9` / VNI 3; Host 2 is `10.123.0.17` / VNI 8.',
        'Both target Storage 1 at `198.18.250.10:2049`. Filter TCP and enable Related traffic.', '',
        'The Host 1 read script mounts automatically and reads the existing 1 GiB qualification file.',
        'Its mount remains available for repeated reads; run the unmount script when finished.',
        'Existing mounts are not used or removed. Host 2 mount tests use a fresh temporary directory.',
        'Traffic defaults to 30 seconds. Add `--seconds 10`, `--readers 1` (reads),',
        'or `--parallel 16` (probes). Ctrl+C stops the workload. `--help` lists options.', '',
        'Controller commands authenticate using existing files inside their controller VM.',
        'Credentials are neither embedded in these files nor printed.',
        '`nico-configure-*` and `netris-configure-storage1` issue writes when explicitly run.',
        'They reapply the verified bindings, refuse configuration drift, and retain private journals',
        'in `/var/tmp/vmctl-viz-configure-*` in the controller guest. Writes are not retried.',
        'After both NICo configuration commands, run `nico-wait-ready.sh` before traffic.', '',
        '| Spark5 script | Target VM | Effect |', '| --- | --- | --- |']
    lines += [f'| `{r["name"]}.sh` | `{r["vm"]}` | {r["effect"]} |' for r in records]
    (output / 'README.md').write_text('\n'.join(lines) + '\n')
    (output / 'install-vms.py').write_text((HERE / 'install_manual.py').read_text())
    (output / 'install-vms.py').chmod(0o755)
    manifest = {'commands': records, 'networks': networks, 'sha256': {
        str(path.relative_to(output)): hashlib.sha256(path.read_bytes()).hexdigest()
        for path in sorted(output.rglob('*')) if path.is_file() and path.name != 'manifest.json'}}
    (output / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    return manifest


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--networks', type=Path, default=HERE / 'networks.json')
    args = parser.parse_args()
    manifest = build(args.output, json.loads(args.networks.read_text()))
    print(f'Built {len(manifest["commands"])} command pairs in {args.output}')
