#!/bin/sh
set -eu
package_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
exec "$package_dir/vmctl-viz-server" --dist "$package_dir/dist" "$@"
