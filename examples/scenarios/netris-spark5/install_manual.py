#!/usr/bin/env python3
"""Install a built manual bundle into each named VM from the Spark5 host."""
import argparse
import base64
import json
from pathlib import Path
import subprocess

GUEST_INSTALLER = r'''
import base64, datetime, json, os
from pathlib import Path

home = Path.home()
root = home / 'netris-demo'
root.mkdir(mode=0o755, exist_ok=True)
stamp = datetime.datetime.now(datetime.timezone.utc).strftime('%Y%m%dT%H%M%S%fZ')
changed = []
for name, entry in payload['files'].items():
    path = root / name
    path.parent.mkdir(parents=True, exist_ok=True)
    content = base64.b64decode(entry['content'])
    if path.exists() and path.read_bytes() != content:
        backup = root / 'backups' / stamp / name
        backup.parent.mkdir(parents=True, exist_ok=True)
        backup.write_bytes(path.read_bytes())
    temporary = path.with_name(path.name + '.installing')
    temporary.write_bytes(content)
    temporary.chmod(entry['mode'])
    temporary.replace(path)
    changed.append(name)

hook = '# vmctl-netris-demo environment\n[ ! -r "$HOME/netris-demo/env.sh" ] || . "$HOME/netris-demo/env.sh"\n'
# Login profiles may prepend ~/bin after sourcing .bashrc. Apply the environment
# at the end of the profile Bash actually reads, as well as in non-login shells.
profile = next((home / name for name in ('.bash_profile', '.bash_login', '.profile')
                if (home / name).exists()), home / '.profile')
for rc in (home / '.bashrc', profile):
    before = rc.read_text() if rc.exists() else ''
    if '# vmctl-netris-demo environment' not in before:
        backup = root / (rc.name.lstrip('.') + '.before-' + stamp)
        backup.write_text(before)
        backup.chmod(0o600)
        with rc.open('a') as stream:
            stream.write('\n' + hook)

history = home / '.bash_history'
seed = (root / 'history.txt').read_text()
existing = history.read_text(errors='replace') if history.exists() else ''
if not existing.endswith(seed):
    # Append only: preserve all existing commands and multiline history entries.
    with history.open('a') as stream:
        if existing and not existing.endswith('\n'):
            stream.write('\n')
        stream.write(seed)
    history.chmod(0o600)
print(json.dumps({'vm': payload['vm'], 'directory': str(root), 'scripts': payload['commands'],
                  'history_seeded': True, 'bashrc_hook': True, 'login_hook': profile.name}))
'''


def guest_files(bundle, vm, commands):
    files = {}
    for command in commands:
        files['bin/' + command['name']] = ((bundle / command['guest_script']).read_bytes(), 0o755)
    help_lines = [vm, '', 'Run in this order:']
    for index, command in enumerate(commands, 1):
        help_lines.append(f'{index:2}. {command["name"]:<29} {command["effect"]}')
    help_lines += ['', 'Demo order: NICo -> Netris -> ToR 2 / Storage 1 -> Host 1 -> Host 2.',
                   'Start Network capture before traffic.']
    if vm.endswith(('host-1', 'host-2')):
        help_lines += ['Traffic: --seconds 1..60; reads: --readers 1..4; probes: --parallel 1..128.']
    if vm.endswith(('nico', 'netris')):
        help_lines += ['configure commands write the displayed PATCH/PUT. Inspection commands read only.']
    help_text = '\n'.join(help_lines) + '\n'
    files['bin/demo-help'] = (('#!/usr/bin/env bash\ncat <<\'VMCTL_DEMO_HELP\'\n' + help_text + 'VMCTL_DEMO_HELP\n').encode(), 0o755)
    # history -n also imports the seeded commands into already-open UI terminals.
    files['env.sh'] = (b'''# source ~/netris-demo/env.sh
_vmctl_demo_set_path() {
    local remaining="${PATH-}" entry updated="$HOME/netris-demo/bin"
    while [[ "$remaining" == *:* ]]; do
        entry="${remaining%%:*}"
        remaining="${remaining#*:}"
        [[ "$entry" == "$HOME/netris-demo/bin" ]] || updated+=":$entry"
    done
    [[ "$remaining" == "$HOME/netris-demo/bin" ]] || updated+=":$remaining"
    export PATH="$updated"
}
_vmctl_demo_set_path
unset -f _vmctl_demo_set_path
if [ -n "${BASH_VERSION:-}" ]; then
    hash -r
    case $- in *i*) history -n ;; esac
fi
''', 0o644)
    history_commands = ['source ~/netris-demo/env.sh', 'demo-help'] + [c['name'] for c in commands]
    # Up recalls setup/help first, followed by the run order.
    files['history.txt'] = (('\n'.join(reversed(history_commands)) + '\n').encode(), 0o644)
    files['README.txt'] = (('source ~/netris-demo/env.sh\ndemo-help\n\n' + help_text).encode(), 0o644)
    return {name: {'content': base64.b64encode(content).decode(), 'mode': mode}
            for name, (content, mode) in files.items()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('bundle', type=Path)
    parser.add_argument('--vm-bin', default='/usr/local/bin/vm')
    args = parser.parse_args()
    manifest = json.loads((args.bundle / 'manifest.json').read_text())
    for vm in dict.fromkeys(c['vm'] for c in manifest['commands']):
        commands = [c for c in manifest['commands'] if c['vm'] == vm]
        payload = {'vm': vm, 'commands': [c['name'] for c in commands],
                   'files': guest_files(args.bundle, vm, commands)}
        source = 'payload = ' + repr(payload) + '\n' + GUEST_INSTALLER
        subprocess.run([args.vm_bin, 'shell', vm, '--', 'python3', '-'],
                       input=source, text=True, check=True, timeout=60)


if __name__ == '__main__':
    main()
