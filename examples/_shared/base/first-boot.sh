#!/usr/bin/env bash
set -euo pipefail
source /etc/vm/environment
# Keep the root image's runtime SSH identity contract.
/usr/local/libexec/vm-library-authorize-key
if [[ -x /opt/tutorial/configure.sh ]]; then
    /opt/tutorial/configure.sh
fi
mkdir -p /var/lib/tutorial
touch /var/lib/tutorial/configured
