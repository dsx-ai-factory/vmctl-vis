<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# vmctl-vis

Extract the entire ZIP into a folder you want to keep. No Rust, Python, or Node.js
installation is needed. Choose x64 for Intel/AMD computers, or arm64 for Apple
Silicon, Windows on ARM, and 64-bit ARM Linux computers.

## Desktop

- **Windows:** double-click `vmctl-vis.exe`.
- **macOS:** drag `vmctl-vis.app` to Applications, then open it.
- **Linux:** run `./vmctl-vis` from the extracted folder.

Open a stack through File → Open, or pass its path on the command line.
Use `--demo` to open an example without vmctl installed.

Windows requires Windows 10/11. macOS requires macOS 11 or newer. Linux requires
glibc 2.35 or newer (Ubuntu 22.04+, Debian 12+, or equivalent) and a graphical
session for the desktop app. ARM packages target ARM64, not 32-bit ARM.

Linux desktop packages need the system graphics libraries. On Ubuntu/Debian:

```sh
sudo apt-get install libx11-6 libxi6 libxrandr2 libxcursor1 libxinerama1 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libegl1 libgl1
```

The Windows executables are unsigned; the macOS app is ad-hoc signed and is not
notarized. For a trusted download blocked by macOS, use System Settings → Privacy
& Security → Open Anyway. On Windows, use More info → Run anyway if SmartScreen
offers it. Managed computers may require administrator approval.

## Browser

Keep the server, `dist` directory, and launcher together. Run:

- **Windows:** `launch-web.cmd`
- **macOS:** `launch-web.command`
- **Linux:** `./launch-web.sh`

Open the **Launcher** URL printed in the terminal. Keep that terminal open;
press Ctrl+C to stop the server. Pass a stack path or server flags to the launcher,
for example `./launch-web.sh /path/to/vm.yaml`. The server listens only on localhost
by default.

Connection tokens are off by default. Pass `--require-token` to require a session
token, for example `./launch-web.sh --require-token`. The printed Launcher URL
includes the token when enabled. For the desktop app, use
`--backend http://HOST:8787 --backend-token TOKEN` to connect to an existing backend
that requires a token.

## Live VM controls

Install vmctl separately and put its `vm` executable on `PATH`, or pass
`--vm-bin /path/to/vm` when starting vmctl-vis or the browser launcher. The release
does not include vmctl, VM images, or a hypervisor. Host bridge traffic capture
requires a Linux backend. Editing and diagram export work without vmctl.

## Verify the download

Download `SHA256SUMS` from the same release. On Linux use `sha256sum` and on macOS
use `shasum -a 256` on the ZIP, then compare with its entry in `SHA256SUMS`.
On Windows use `Get-FileHash .\vmctl-vis-*.zip -Algorithm SHA256` in PowerShell.

Source and documentation: https://github.com/NVIDIA-dev/vmctl-vis
