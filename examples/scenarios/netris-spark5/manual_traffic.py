#!/usr/bin/env python3
"""Manual traffic and owned mounts for the retained Spark5 lab."""
import argparse
import fcntl
import ipaddress
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile

import nfs

STATE = Path('/run/vmctl-netris-demo')
PREFIX = 'vmctl-manual-host1-storage1-'
EXPORT = '198.18.250.10:/srv/nfs/vpc'
READ_FILE = 'qualification/dd-three-d752a59392ad40b2a6963c748f155f5b.bin'


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def saved_mount(state):
    if not state.exists():
        return None
    mount = Path(json.loads(state.read_text())['mount'])
    require(mount.parent == Path('/mnt') and mount.name.startswith(PREFIX)
            and not mount.is_symlink(), 'Invalid saved mount path')
    if mount.exists() and nfs.mounted(mount):
        source = nfs.command(['findmnt', '-rn', '-M', str(mount), '-o', 'SOURCE']).strip()
        require(source == EXPORT, 'Saved mount has another NFS source')
    return mount


def ensure_mount(state, server):
    mount = saved_mount(state)
    if mount is not None:
        require(mount.exists() and nfs.mounted(mount),
                'Saved mount is unavailable; run host1-storage1-unmount')
        print('Mount         ' + str(mount), flush=True)
        return mount
    mount = Path(tempfile.mkdtemp(prefix=PREFIX, dir='/mnt'))
    try:
        nfs.mount_export(server, mount)
        state.write_text(json.dumps({'mount': str(mount)}) + '\n')
        state.chmod(0o600)
    except BaseException:
        nfs.cleanup(mount, None)
        raise
    print('Mount         ' + str(mount), flush=True)
    return mount


def unmount(state):
    mount = saved_mount(state)
    if mount is None:
        print('Mount         Not mounted', flush=True)
        return
    if mount.exists() and nfs.mounted(mount):
        nfs.command(['umount', str(mount)], timeout=20)
    if mount.exists():
        mount.rmdir()
    state.unlink()
    print('Mount         Removed', flush=True)


def mount_test(server):
    mount = Path(tempfile.mkdtemp(prefix='vmctl-manual-host2-storage1-', dir='/mnt'))
    try:
        try:
            nfs.mount_export(server, mount)
        except subprocess.TimeoutExpired:
            pass
        except subprocess.CalledProcessError as error:
            detail = error.stderr.decode(errors='replace').lower()
            require(any(s in detail for s in ('timed out', 'no route to host', 'network is unreachable')),
                    'Mount failed for a reason other than network isolation')
        else:
            raise RuntimeError('Storage 1 mounted from Host 2')
        require(not nfs.mounted(mount), 'Storage 1 mounted from Host 2')
    finally:
        nfs.cleanup(mount, None)
    print('NFS mount     BLOCKED', flush=True)


def read_existing_file(mount, seconds, readers):
    target = mount / READ_FILE
    # The export root-squashes UID 0; inspect and read as the tenant.
    try:
        size = int(nfs.command(['stat', '-c', '%s', str(target)], tenant=True))
    except subprocess.CalledProcessError:
        raise RuntimeError('Cannot read storage test file: ' + str(target)) from None
    file_mib = size // (1024 * 1024)
    require(file_mib > 0, 'Storage test file is empty')
    # Small direct-I/O chunks finish promptly when the traffic window ends.
    nfs.read_stream(target, seconds, readers, file_mib, chunk_mib=min(128, file_mib))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=['mount', 'read', 'unmount', 'probe', 'mount-test'])
    parser.add_argument('--host', type=int, choices=[1, 2], required=True)
    parser.add_argument('--server', default='198.18.250.10')
    parser.add_argument('--seconds', type=float, default=30)
    parser.add_argument('--readers', type=int, default=3)
    parser.add_argument('--parallel', type=int, default=32)
    args = parser.parse_args()
    if not 1 <= args.seconds <= 60 or not 1 <= args.readers <= 4 or not 1 <= args.parallel <= 128:
        parser.error('Use 1–60 seconds, 1–4 readers, and 1–128 connections')
    require(os.geteuid() == 0, 'Run with sudo')
    require(args.server == '198.18.250.10', 'Storage 1 must be 198.18.250.10')
    expected_host = 1 if args.action in ('mount', 'read', 'unmount') else 2
    require(args.host == expected_host, 'Wrong host for this command')
    for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, nfs.interrupted)
    if args.action != 'unmount':
        args.cidr = '10.123.0.8/29' if args.host == 1 else '10.123.0.16/29'
        args.source = str(ipaddress.ip_network(args.cidr).network_address + 1)
        nfs.validate_route(args)
    if args.action == 'probe':
        nfs.connection_burst(args.server, args.source, args.seconds, args.parallel)
        return
    if args.action == 'mount-test':
        mount_test(args.server)
        return
    STATE.mkdir(mode=0o700, exist_ok=True)
    require(not STATE.is_symlink() and STATE.stat().st_uid == 0, 'Invalid mount state directory')
    with (STATE / 'host1-storage1.lock').open('a') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise RuntimeError('Host 1 storage command is already running') from None
        state = STATE / 'host1-storage1.json'
        if args.action == 'unmount':
            unmount(state)
            return
        mount = ensure_mount(state, args.server)
        if args.action == 'read':
            read_existing_file(mount, args.seconds, args.readers)


if __name__ == '__main__':
    main()
