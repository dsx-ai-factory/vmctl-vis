#!/usr/bin/env python3
"""Bounded NFS read streams or connection bursts, run through scenario terminals."""
import argparse
from concurrent.futures import ThreadPoolExecutor, wait
import errno
import ipaddress
import json
from pathlib import Path
import select
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import uuid

TENANT = {'user': 1000, 'group': 1000, 'extra_groups': []}


def stop_child(child):
    if child.poll() is None:
        child.terminate()
        try:
            child.wait(timeout=3)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait(timeout=3)


def command(argv, *, timeout=30, tenant=False):
    # Own and reap each child even when the scenario closes its terminal.
    child = subprocess.Popen(argv, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                             start_new_session=True, **(TENANT if tenant else {}))
    try:
        stdout, stderr = child.communicate(timeout=timeout)
        if child.returncode:
            raise subprocess.CalledProcessError(child.returncode, argv, stdout, stderr)
        return stdout.decode()
    finally:
        stop_child(child)


def await_start():
    print('Traffic       READY', flush=True)
    if not select.select([sys.stdin], [], [], 180)[0] or sys.stdin.readline().strip() != 'start':
        raise RuntimeError('Scenario did not start the traffic window')
    # Clear preparation output when the scenario starts the on-camera workload.
    print('\033[2J\033[H', end='', flush=True)


def validate_route(args):
    route = json.loads(command(['ip', '-j', 'route', 'get', args.server]))[0]
    source = route.get('prefsrc') or route.get('src')
    if not source or ipaddress.ip_address(source) not in ipaddress.ip_network(args.cidr) or not route.get('gateway'):
        raise RuntimeError('Storage route does not traverse the tenant DPU')
    if args.source and source != args.source:
        raise RuntimeError('Storage source IP differs from the scenario traffic filter')
    links = json.loads(command(['ip', '-j', 'link']))
    if {link['ifname'] for link in links} != {'lo', route['dev']}:
        raise RuntimeError('Unexpected compute interface; check the tenant data path')
    command(['ping', '-I', source, '-c', '2', '-W', '2', route['gateway']], timeout=8)
    return source, route['gateway']


def read_stream(target, seconds, readers, file_mib, *, chunk_mib=None):
    argv = ['dd', 'if=' + str(target), 'of=/dev/null', 'bs=1M', 'iflag=direct', 'status=none']
    if chunk_mib is not None:
        if not 1 <= chunk_mib <= file_mib:
            raise ValueError('Read chunk must fit inside the file')
        argv.append('count=' + str(chunk_mib))
        file_mib = chunk_mib
    print(f'Readers       {readers} parallel · {file_mib} MiB/read · direct I/O', flush=True)
    print(f'NFS reads     RUNNING · {seconds:g}s', flush=True)
    children = []
    completed = 0
    started = time.monotonic()
    deadline = started + seconds
    report_at = started + 4
    try:
        while time.monotonic() < deadline or children:
            for child in children[:]:
                status = child.poll()
                if status is not None:
                    _, stderr = child.communicate()
                    children.remove(child)
                    if status:
                        raise RuntimeError('dd read failed: ' + stderr.decode(errors='replace').strip())
                    completed += 1
            now = time.monotonic()
            while now < deadline and len(children) < readers:
                children.append(subprocess.Popen(argv, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                                 start_new_session=True, **TENANT))
            if now >= report_at:
                print(f'Data read     {completed * file_mib / 1024:.2f} GiB', flush=True)
                report_at = now + 4
            if now > deadline + 10:
                raise RuntimeError('dd readers did not finish within the cleanup deadline')
            time.sleep(0.05)
        if completed < readers:
            raise RuntimeError('No complete NFS read from every reader')
        total = completed * file_mib * 1024 * 1024
        print(f'Data read     {total / 1024**3:.2f} GiB · {total / 1024**2 / (time.monotonic() - started):.1f} MiB/s', flush=True)
        print('NFS reads     PASS', flush=True)
        return total
    finally:
        for child in children:
            stop_child(child)
            child.communicate()


def create_file(target, file_mib):
    command(['dd', 'if=/dev/zero', 'of=' + str(target), 'bs=1M',
             'count=' + str(file_mib), 'conv=excl,fsync', 'status=none'],
            timeout=60, tenant=True)


def connection_burst(server, source, seconds, parallel):
    # A blocked TCP handshake cannot issue an NFS READ. Keep that distinction
    # explicit, and never count refusal/authentication errors as isolation.
    counts = {'attempts': 0, 'blocked': 0, 'connected': 0}
    errors = []
    lock = threading.Lock()
    stopped = threading.Event()
    deadline = time.monotonic() + seconds

    def worker():
        while not stopped.is_set() and time.monotonic() < deadline:
            started = time.monotonic()
            with lock:
                counts['attempts'] += 1
            try:
                with socket.create_connection((server, 2049), timeout=1, source_address=(source, 0)):
                    pass
            except OSError as error:
                if isinstance(error, TimeoutError) or error.errno in (errno.ETIMEDOUT, errno.EHOSTUNREACH, errno.ENETUNREACH):
                    with lock:
                        counts['blocked'] += 1
                else:
                    with lock:
                        errors.append(type(error).__name__)
                    stopped.set()
            else:
                with lock:
                    counts['connected'] += 1
                stopped.set()
            # At most two new connections per worker per second, including when
            # an unreachable route fails immediately. No unbounded retry loop.
            stopped.wait(max(0, 0.5 - (time.monotonic() - started)))

    print(f'TCP probes    RUNNING · {parallel} parallel · {seconds:g}s', flush=True)
    executor = ThreadPoolExecutor(max_workers=parallel)
    try:
        pending = {executor.submit(worker) for _ in range(parallel)}
        report_at = time.monotonic() + 4
        while pending:
            _, pending = wait(pending, timeout=0.25)
            if time.monotonic() >= report_at:
                with lock:
                    print(f"Attempts      {counts['attempts']} · blocked {counts['blocked']} · connected {counts['connected']}", flush=True)
                report_at = time.monotonic() + 4
    finally:
        stopped.set()
        executor.shutdown(wait=True, cancel_futures=True)
    print(f"Attempts      {counts['attempts']} · blocked {counts['blocked']} · connected {counts['connected']}", flush=True)
    if errors or counts['connected'] or counts['blocked'] != counts['attempts'] or counts['attempts'] < parallel:
        raise RuntimeError(f"TCP isolation check failed: {counts['connected']} connected, "
                           f"{counts['blocked']}/{counts['attempts']} blocked, "
                           f"errors: {', '.join(sorted(set(errors))) or 'none'}")
    print('TCP 2049      BLOCKED', flush=True)
    return counts


def mounted(path):
    result = subprocess.run(['mountpoint', '-q', str(path)], timeout=5)
    if result.returncode not in (0, 32):
        raise RuntimeError('Cannot determine demo mount state')
    return result.returncode == 0


def mount_export(server, mount):
    # NFS soft maps RPC timeouts to EIO; softerr preserves ETIMEDOUT so the
    # negative probe can distinguish network timeout from unrelated I/O errors.
    return command(['mount', '-t', 'nfs4', '-o',
        'vers=4.2,proto=tcp,softerr,timeo=5,retrans=1,retry=0,nosuid,nodev',
        server + ':/srv/nfs/vpc', str(mount)], timeout=15)


def cleanup(mount, target):
    if mounted(mount):
        try:
            if target is not None:
                command(['rm', '-f', '--', str(target)], tenant=True)
        finally:
            command(['umount', str(mount)], timeout=20)
    mount.rmdir()


def interrupted(signum, frame):
    raise InterruptedError(f'Traffic interrupted by signal {signum}')


def main():
    p = argparse.ArgumentParser()
    p.add_argument('expect', choices=['allow', 'deny'])
    p.add_argument('--host', required=True)
    p.add_argument('--server', required=True)
    p.add_argument('--cidr', required=True)
    p.add_argument('--source')
    p.add_argument('--seconds', type=float, default=20)
    p.add_argument('--readers', type=int, default=3)
    p.add_argument('--file-mib', type=int, default=512)
    p.add_argument('--parallel', type=int, default=128)
    p.add_argument('--wait-for-start', action='store_true')
    args = p.parse_args()
    if not 1 <= args.seconds <= 60 or not 1 <= args.readers <= 4 or not 1 <= args.parallel <= 128 or not 16 <= args.file_mib <= 1024:
        p.error('Use 1–60 seconds, 1–4 readers, 1–128 connections, and a 16–1024 MiB file')
    for sig in (signal.SIGHUP, signal.SIGTERM, signal.SIGINT):
        signal.signal(sig, interrupted)
    source, gateway = validate_route(args)
    mount = Path(tempfile.mkdtemp(prefix='vmctl-viz-demo-', dir='/mnt'))
    target = None
    try:
        if args.expect == 'allow':
            mount_export(args.server, mount)
            target = mount / 'qualification' / ('viz-' + uuid.uuid4().hex)
            create_file(target, args.file_mib)
        if args.wait_for_start:
            await_start()
        print(f'Host {args.host}   ->   {args.server}:2049', flush=True)
        print(f'Source {source}   DPU gateway {gateway}   REACHABLE', flush=True)
        if args.expect == 'allow':
            print('NFS mount     READY', flush=True)
            read_stream(target, args.seconds, args.readers, args.file_mib)
        else:
            connection_burst(args.server, source, args.seconds, args.parallel)
            try:
                mount_export(args.server, mount)
            except subprocess.TimeoutExpired:
                pass
            except subprocess.CalledProcessError as error:
                text = error.stderr.decode(errors='replace').lower()
                if not any(message in text for message in ['timed out', 'no route to host', 'network is unreachable']):
                    raise RuntimeError('NFS mount failed for a reason other than network isolation') from error
            else:
                raise RuntimeError('Isolation failed: NFS mount succeeded')
            if mounted(mount):
                raise RuntimeError('Isolation failed: NFS mount succeeded')
            print('NFS mount     BLOCKED', flush=True)
    finally:
        cleanup(mount, target)
    print('Test I/O      STOPPED', flush=True)
    print('Test mount    REMOVED', flush=True)
    if args.expect == 'deny':
        print('Cross-VPC isolation   PASS', flush=True)


if __name__ == '__main__':
    main()
