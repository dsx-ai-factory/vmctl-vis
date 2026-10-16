#!/usr/bin/env bash
set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../_shared/host.sh"
wait_guest client curl --fail --silent --max-time 3 http://10.102.0.20:8080/ | grep -F 'Hello from the office web server'
guest web systemctl is-active tutorial-web
printf '02-first-service: PASS\n'
