#!/usr/bin/env python3
"""Fresh NFS read/write or isolation check with tenant-route validation.

Use dedicated temporary mounts; never unmount the lab's existing mounts. A
negative result requires a healthy DPU gateway and a network-level TCP failure.
"""
import argparse
import errno
import ipaddress
import json
from pathlib import Path
import socket
import subprocess
import tempfile
import time
import uuid


def main():
    p = argparse.ArgumentParser()
    p.add_argument('expect', choices=['allow', 'deny'])
    p.add_argument('--host', required=True)
    p.add_argument('--server', required=True)
    p.add_argument('--cidr', required=True)
    p.add_argument('--source', help='Require the source IP used by the scenario traffic filter')
    p.add_argument('--cycles', type=int, default=3)
    p.add_argument('--attempts', type=int, default=1)
    args = p.parse_args()
    if not 1 <= args.cycles <= 20:
        p.error('--cycles must be 1–20')
    if not 1 <= args.attempts <= 6 or (args.expect == 'allow' and args.attempts != 1):
        p.error('--attempts must be 1–6 for deny, 1 for allow')
    print(f'Compute Host {args.host}   ->   {args.server}:2049', flush=True)
    print('Tenant route   CHECKING', flush=True)
    route = json.loads(subprocess.check_output(['ip', '-j', 'route', 'get', args.server], text=True))[0]
    source = route.get('prefsrc') or route.get('src')
    if not source or ipaddress.ip_address(source) not in ipaddress.ip_network(args.cidr) or not route.get('gateway'):
        raise RuntimeError('Storage route does not traverse the tenant DPU')
    if args.source and source != args.source:
        raise RuntimeError('Storage source IP differs from the scenario traffic filter')
    links = json.loads(subprocess.check_output(['ip', '-j', 'link'], text=True))
    if {link['ifname'] for link in links} != {'lo', route['dev']}:
        raise RuntimeError('Unexpected compute interface; check the tenant data path')
    subprocess.run(['ping', '-I', source, '-c', '2', '-W', '2', route['gateway']],
                   check=True, capture_output=True, timeout=8)
    print(f"Source {source}   DPU gateway {route['gateway']}", flush=True)
    print('DPU gateway   REACHABLE', flush=True)
    for attempt in range(args.attempts):
        if args.expect == 'deny':
            print(f'NFS TCP attempt {attempt + 1}/{args.attempts}   CONNECTING', flush=True)
        try:
            with socket.create_connection((args.server, 2049), timeout=6, source_address=(source, 0)):
                pass
        except OSError as error:
            if args.expect != 'deny' or not (isinstance(error, TimeoutError) or error.errno in
                    (errno.ETIMEDOUT, errno.EHOSTUNREACH, errno.ENETUNREACH)):
                raise RuntimeError('NFS TCP failed without proving isolation') from error
            print(f'NFS TCP attempt {attempt + 1}/{args.attempts}   BLOCKED', flush=True)
        else:
            if args.expect == 'deny':
                raise RuntimeError('Isolation failed: storage TCP is reachable')
            print('NFS TCP       CONNECTED', flush=True)
        if attempt + 1 < args.attempts:
            time.sleep(2)
    mount = Path(tempfile.mkdtemp(prefix='vmctl-viz-demo-', dir='/mnt'))
    try:
        timed_out = False
        try:
            result = subprocess.run(['mount', '-t', 'nfs4', '-o',
                'vers=4.2,proto=tcp,soft,timeo=5,retrans=1,retry=0,nosuid,nodev',
                args.server + ':/srv/nfs/vpc', str(mount)], capture_output=True, text=True, timeout=15)
        except subprocess.TimeoutExpired:
            if args.expect != 'deny':
                raise
            timed_out = True
        mounted = subprocess.run(['mountpoint', '-q', str(mount)]).returncode == 0
        if args.expect == 'deny':
            if mounted:
                raise RuntimeError('Isolation failed: NFS mount succeeded')
            if not timed_out and not any(message in result.stderr.lower() for message in
                    ['timed out', 'no route to host', 'network is unreachable']):
                raise RuntimeError('NFS mount failed for a reason other than network isolation')
            print('NFS mount     BLOCKED', flush=True)
            print('Cross-VPC isolation   PASS', flush=True)
            return
        if not mounted or result.returncode:
            raise RuntimeError('NFS mount failed')
        print('NFS mount     READY', flush=True)
        # Run data IO as the tenant UID. The root-squashed export has an existing
        # qualification directory; only this run's unique file is touched.
        target = mount / 'qualification' / ('viz-' + uuid.uuid4().hex)
        child = '''import hashlib,os,sys,time
os.setgroups([]);os.setgid(1000);os.setuid(1000)
p=sys.argv[1];data=b"NICo + Netris: VPC-isolated NFS\\n"*131072
try:
 expected=hashlib.sha256(data).hexdigest()
 for n in range(int(sys.argv[2])):
  with open(p,'xb' if n==0 else 'wb') as f:f.write(data);f.flush();os.fsync(f.fileno())
  with open(p,'rb') as f:actual=hashlib.sha256(f.read()).hexdigest()
  if actual!=expected:raise RuntimeError('NFS readback mismatch')
  time.sleep(1)
 print('Write + fsync + read   PASS',flush=True)
 print('SHA-256   '+expected[:24],flush=True)
finally:
 if os.path.exists(p):os.unlink(p)
'''
        subprocess.run(['python3', '-c', child, str(target), str(args.cycles)], check=True, timeout=45)
    finally:
        probe = subprocess.run(['mountpoint', '-q', str(mount)])
        if probe.returncode == 0:
            subprocess.run(['umount', str(mount)], check=True, timeout=20)
        elif probe.returncode != 32:
            raise RuntimeError('Cannot determine demo mount state')
        mount.rmdir()
    # A scenario must wait for these lines and the command's successful exit
    # before advancing. IO children have exited and the temporary mount is gone.
    print('Demo I/O      STOPPED', flush=True)
    print('Demo mount    REMOVED', flush=True)


if __name__ == '__main__':
    main()
