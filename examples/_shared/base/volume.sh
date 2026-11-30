#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

# Only the tutorial's one 1-GiB disk with a vmctl volume serial is eligible.
set -euo pipefail
mount_data() {
    local candidates=() path disk status uuid
    for path in /dev/disk/by-id/virtio-*; do
        [[ -e $path && ${path##*/} =~ ^virtio-[0-9a-f]{20}$ ]] || continue
        if [[ $(blockdev --getsize64 "$path") == 1073741824 ]]; then candidates+=("$path"); fi
    done
    [[ ${#candidates[@]} == 1 ]] || { echo 'Expected exactly one tutorial 1-GiB volume' >&2; return 1; }
    disk=${candidates[0]}
    if blkid "$disk"; then
        [[ $(blkid -s TYPE -o value "$disk") == ext4 && $(blkid -s LABEL -o value "$disk") == tutorial-data ]] || {
            echo 'Refusing to format or mount an unfamiliar filesystem' >&2; return 1;
        }
    else
        status=$?
        [[ $status == 2 ]] || return "$status"
        mkfs.ext4 -q -L tutorial-data "$disk"
    fi
    uuid=$(blkid -s UUID -o value "$disk")
    mkdir -p /srv/data
    if ! grep -q "^UUID=$uuid " /etc/fstab; then
        printf 'UUID=%s /srv/data ext4 defaults 0 2\n' "$uuid" >>/etc/fstab
    fi
    mountpoint -q /srv/data || mount /srv/data
}
