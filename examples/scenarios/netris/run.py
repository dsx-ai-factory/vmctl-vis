#!/usr/bin/env python3
"""Start vis with a local scenario and an existing remote backend connection."""
import argparse
from pathlib import Path
import subprocess


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('scenario', type=Path)
    p.add_argument('--bin', type=Path, required=True)
    p.add_argument('--token-file', type=Path)
    p.add_argument('--backend', default='http://100.87.147.58:8787')
    p.add_argument('--backend-source', default='/home/dt-admin/nico-netris-e2e-20261016/source/examples/nico-netris/vm.yaml')
    p.add_argument('--interactive', action='store_true', help='Show the scenario on the desktop')
    p.add_argument('--xvfb', type=Path, default=Path('Xvfb'), help='Private display executable')
    args = p.parse_args()
    command = [str(args.bin.resolve()), '--scenario', str(args.scenario.resolve()),
        '--backend', args.backend,
        '--scenario-backend-source', args.backend_source]
    if args.token_file:
        command.extend(['--backend-token', args.token_file.read_text().strip()])
    if not args.interactive:
        command.extend(['--scenario-headless', '--scenario-xvfb', str(args.xvfb)])
    return subprocess.run(command).returncode


if __name__ == '__main__':
    raise SystemExit(main())
