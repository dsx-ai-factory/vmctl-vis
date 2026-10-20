#!/usr/bin/env python3
"""Read-only guest diagnostics, invoked only through scenario terminal.run."""
import json
import argparse
import os
from pathlib import Path
import subprocess


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--require-no-legacy-readers', action='store_true')
    args = parser.parse_args()
    legacy = []
    print('NFS mounts', flush=True)
    for line in Path('/proc/mounts').read_text().splitlines():
        if ' nfs' in line:
            print(line, flush=True)
    print('NFS sockets', flush=True)
    subprocess.run(['ss', '-tnp', '( dport = :2049 or sport = :2049 )'], check=True)
    print('Workload processes and open mount files', flush=True)
    own = set()
    pid = os.getpid()
    while pid > 1:
        own.add(pid)
        status = (Path('/proc') / str(pid) / 'status').read_text()
        pid = int(next(line.split()[1] for line in status.splitlines() if line.startswith('PPid:')))
    for proc in Path('/proc').iterdir():
        if not proc.name.isdigit() or int(proc.name) in own:
            continue
        try:
            command = (proc / 'cmdline').read_bytes().replace(b'\0', b' ').decode(errors='replace')
            if command.startswith(('dd ', '/usr/bin/dd ', '/bin/dd ')) and 'if=/mnt/netris-dd-three-' in command:
                legacy.append(int(proc.name))
            files = []
            for fd in (proc / 'fd').iterdir():
                try:
                    target = os.readlink(fd)
                    if target.startswith('/mnt/'):
                        files.append(target)
                except OSError:
                    pass
            if files or any(s in command for s in ['qualification/', 'vmctl-viz-demo-', 'nfs-demo', 'fio ', 'dd if=']):
                parents = []
                parent = int(proc.name)
                while parent > 1 and len(parents) < 6:
                    path = Path('/proc') / str(parent)
                    status = (path / 'status').read_text()
                    parent = int(next(line.split()[1] for line in status.splitlines() if line.startswith('PPid:')))
                    path = Path('/proc') / str(parent)
                    parents.append({'pid': parent, 'command': (path / 'cmdline').read_bytes().replace(b'\0', b' ').decode(errors='replace')[:4000]})
                print(json.dumps({'pid': int(proc.name), 'command': command[:1200], 'files': files, 'parents': parents}), flush=True)
        except (OSError, ProcessLookupError):
            pass
    if args.require_no_legacy_readers and legacy:
        raise RuntimeError('Legacy NFS readers are still running: ' + ','.join(map(str, legacy)))
    print('Legacy NFS readers   NONE' if not legacy else 'Legacy NFS readers   RUNNING', flush=True)


if __name__ == '__main__':
    main()
