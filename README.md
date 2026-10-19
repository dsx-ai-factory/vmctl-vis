# vmctl-viz

A prototype **vmctl stack launcher and editor** in Rust. Manage stacks, watch
their resources, or edit YAML through typed forms and a topology canvas.
The same egui UI runs natively with wgpu and in the browser as WebAssembly.

## Launcher prototype

Desktop opens the editor and starts an embedded local backend automatically:

```sh
cargo run -- /path/to/vm.yaml
cargo run --                         # discover existing deployments
cargo run -- --demo                  # edit a synthetic example
```

For the browser, run the backend on the host that owns the VMs:

```sh
just web /path/to/vm.yaml        # build optimized UI and start its backend
just web-vulkan /path/to/vm.yaml # build, start backend, and open Chrome with Vulkan
just web-dev /path/to/vm.yaml    # backend + Trunk with frontend rebuilds
```

`just run`, `just run-dev`, `just web`, `just web-vulkan`, `just web-dev`, and
`just backend` all accept an optional positional stack YAML path. The browser and
backend commands also accept repeatable `--stack PATH` flags for compatibility
and additional stacks.

With `just web`, open the **Launcher** URL printed by the backend. `just web-vulkan`
opens it automatically in Chrome. Its fragment supplies a
connection token, which is removed from the address bar and kept only in memory.
For development, open the printed **Development UI** URL instead. These targets
require Python 3 and forward extra arguments to the backend. `web-dev` rebuilds
the frontend automatically; restart it after backend changes. Ctrl+C or SIGTERM
stops the owned processes, including during builds or if a service fails.
An existing backend is never adopted or stopped; a port conflict fails startup.
To run them independently, use `just backend` and `just web-ui` (optimized) or
`just web-ui-dev` in separate terminals. These frontend-only targets accept
Trunk flags. A static deployment can use the
top-right connection indicator; allow its exact origin with `--allow-origin URL`.
The browser opens the editor directly. Include the connection token fragment to
use live controls, or omit it for an offline editor. Select a discovered manifest
from **File → Open live stack**.

- **Live connect** registers the editor's saved manifest **on the backend host**.
  Registering a file only adds it to the library; it does not run Up.
- Stacks started with `vm stack up -f vm.yaml` in a terminal are discovered
  automatically through `vm stack list`. Opening their original manifest joins
  the same entry, matches stack ownership, and starts observation without
  redeploying anything. The backend must use the same user and vmctl state
  context as the CLI that created the deployment.
- **Apply & restart** validates the current editor model, saves it to the connected
  host manifest, then runs Stop followed by Up. The confirmation names the file
  that will be replaced. Relative assets keep the same base directory. Validation
  failure or a host-file edit detected before saving leaves the file and running VMs untouched.
  A failed restart keeps the saved model and reports the failure in Activity.
  For a stack that has never been applied, it runs Up directly.
- Up prepares VM images automatically: it reuses cached external images, builds
  declared recipes with `vm stack build`, and downloads missing images with `vm pull`.
  Missing parent images are prepared before retrying a build. It then runs
  `vm stack up -f PATH --force`. **Stop** runs `vm stack stop -f PATH`.
  **Down** runs `vm stack down NAME --force`, deleting stack-owned VMs and
  networks while preserving named volumes. A failed Stop aborts the restart.
- The editor overlays live state on VMs, networks, native devices, and volumes.
  VM health is cached vmctl health, not an active guest probe. Networks marked
  **present** are inventory observations, not a claim of connectivity. Legacy
  image declarations appear as **unknown**; the image cache is not observed.
- The backend refreshes after each operation and otherwise waits two seconds
  between observation passes. Clients poll its cached snapshot once a second.
  Errors are surfaced as warnings/unknown state; an unreachable or stale backend
  disables actions. Activity shows image checks, cache reuse, downloads, builds,
  dependency retries, and stack startup in one operation, including each command
  and its live stdout/stderr (bounded to the last 64 KiB).
- **Open live stack** reads the host file without changing it and requires a
  readable compatible manifest. vmctl's manifest status also identifies edits
  since the last Up.
- Connected host YAML files are watched for external edits, including atomic
  editor saves. A short debounce wakes backend observation; the next client
  snapshot reloads a changed model into the graph, resource list, and properties.
  Layout and surviving selections stay in place. Periodic reads remain a fallback
  when filesystem notifications are unavailable.
- If the editor has changes, **Reload host file** replaces them (Undo can restore
  the draft), while **Keep editor changes** retains them for an explicit apply.
  Exporting a copy does not waive this conflict check. Invalid or missing files
  show an error and preserve the last model until the host file is repaired.
  A file change never starts or restarts a stack. External vmctl operations are
  observed independently; **Apply & restart** remains an explicit reviewed action.

The editor provides a single workspace for editing and operating a stack:

- The compact top bar shows **Up** when nothing has changed, switching to
  **Apply & restart** when there are changes to apply. **Stop / Down** stay in
  its adjacent dropdown. **Up** uses the saved host file without rewriting it.
  **File** contains **Open live stack**, YAML export,
  and file commands; **Edit** contains Undo/Redo; **View** contains panels,
  layout reset, and the color theme. The connection indicator opens backend
  settings and shows connection errors on hover. Long stack names truncate
  with the full name and source path on hover. **Draft** identifies the editable
  model; **unexported** marks edits since the last open, export, or apply.
  The export path is in the **Export YAML…** dialog.
  Native manifests automatically match an existing deployment by name and
  source path. **File → Live connect** registers an unapplied saved host manifest.
- Hover over the stack button for **Changes to apply**, **Drift detected**, or
  **No drift detected**. Before deployment, its tooltip reports **Not deployed**;
  resources that do not exist yet are expected, not drift.
  Resource cards show status only after deployment.
  It compares the complete model with the host manifest and vmctl's last-application
  status, plus runtime resource presence and explicit CPU, memory, and MTU values.
  Other runtime properties and inherited defaults are not compared.
  Exporting a copy does not clear unapplied changes. Stale or unavailable inventory
  cannot report a match.
- **Missing**, **Changed**, and **Runtime only** labels appear directly in the tree
  and graph. Select a resource to compare model and runtime values in Properties.
  Runtime-only resources are read-only; their connections are not inferred.
- Connected resources show a compact status dot in each single-line tree row
  and state labels in the graph, including network bands. Hover the tree's status
  dot for details; lost connections show **stale**.
- A VM row's **...** menu, beside its status dot before the name, provides
  **Up / Down / Restart** for existing VMs. Individual **Down stops the VM and
  preserves its disk**. Stack Down still deletes VMs and their disks.
  Missing VMs must be created with the stack button;
  vmctl currently has no command to apply just one VM from a stack manifest.
  Networks, volumes, and native devices are managed through stack operations.
- The editor uses one docking workspace for **Resources**, **Properties**,
  **Topology**, **YAML preview**, **Activity**, **Terminal**, and **Network**.
  Drag any tab onto another panel: the center drop target
  joins its tab group; the four surrounding targets split that region in half.
  Drag split dividers to resize. Dropping away from a target creates a floating
  panel inside the application, whose tab can be dragged back into the workspace.
- Double-click a tab (or right-click it and choose **Maximize panel**) to fill
  the workspace. **Restore layout** returns to the previous arrangement.
  **View** reopens hidden panels and provides **Reset layout**. Panel positions,
  sizes, and tab groups are saved in desktop/browser storage; live sessions
  and temporary maximization are not restored on application restart.
- **Activity** shows the latest stack or VM operation. **Terminal** shows the
  active shell with a session list on the right. Selecting a VM in that list,
  the tree, or the graph opens or resumes its shell in Terminal. **+** creates
  a new shell, including additional independent shells for the same VM.
  **Split** creates another shell for the active VM beside it; its dropdown
  offers **Split down** and **Split another VM**.
  Drag a session onto an edge of another terminal to split with a placement
  preview. Drag dividers to resize; right-click a session and choose **Unsplit
  terminal** to move it into its own group. Click a terminal screen to type.
  Use a session's trash button, **Close**, or select its row and press Delete
  to remove it. A normal `exit` removes the terminal automatically; failed
  shells retain their output with **Relaunch** and **Close terminal** actions.
  Closing the outer panel tab hides it and keeps its sessions or capture running.
- Terminal is an interactive SSH session through `vm shell`: ANSI colors,
  cursor movement, terminal resizing, paste, history scrolling, and Ctrl+C work
  in desktop and browser. Closing a terminal ends its SSH process; switching
  documents/backends also closes the sessions. Switching VMs keeps their shells
  and screen contents alive. Abandoned sessions expire after ten minutes without
  requests. There is no fixed terminal-count limit; each server output buffer
  holds at most 256 KiB.
- Drag across terminal text to select it, then use **Ctrl+C**, **Ctrl+Shift+C**,
  or **Cmd+C** on macOS to copy. **Ctrl+C** with no selection interrupts the
  foreground command. Paste with **Ctrl+V**, **Ctrl+Shift+V**, **Cmd+V**, or
  **Shift+Insert**. Right-click the screen or open **…** for **Copy**, **Paste**,
  and **Copy screen**. Clipboard actions apply to the selected terminal pane.
  A selection holds the displayed output still while the shell continues;
  click, press Escape, type, or scroll to return to live output. Pasting
  preserves Unicode and normalizes line endings, respects bracketed paste,
  and queues up to 1 MiB with an explicit message if the queue is full.
  Browser menu paste, Ctrl+Shift+V, and Shift+Insert need clipboard read
  permission; when unavailable, use the browser's ordinary Ctrl+V or Cmd+V shortcut.

Editing and exporting alone do not deploy anything. **Apply & restart** explicitly
saves the current model to the host file and applies it; Stop and Down do not save edits.

Automatic downloads use the image's explicit registry, or vmctl's
`default-registry` setting in the backend host's `.vm.cfg`. Registry credentials
come from the backend user's existing `vm login` configuration. A name such as
`library/ubuntu-26.04-amd64` needs that registry setting if it is not already
cached; it is not a built-in public download location. Missing registry settings,
authentication failures, and build failures appear in Activity and stop Up
before it applies the stack. Builds and downloads use the same manifest working
directory as the final Up command. All commands use vmctl's normal configuration
and default catalog.

The service binds to loopback, requires a bearer token on every API endpoint,
and permits only explicit browser origins (the two localhost Trunk origins by
default). For another machine, run it there and forward port 8787 over SSH.
This is a single-user prototype, not a public multi-tenant service. HTTP remote
access from an HTTPS UI also needs an appropriate HTTPS proxy.

Opened manifests are registered for the current session. Deployed stacks are
discovered through `vm stack list`; vmctl-viz keeps no separate stack registry
or VM state directory. Old `~/.local/state/vmctl-viz/stacks.json` files are ignored
and can be deleted. The standalone service accepts `--vm-bin`, repeatable
`--stack`, and `--listen`.
Desktop can use an already running service with `--backend URL --backend-token TOKEN`.
Closing desktop stops its embedded backend. If an operation is active, the
close dialog offers **Wait and close**, **Interrupt and close**, or **Keep editing**.
New operations are paused during this decision; waiting lets the admitted
operation finish, including all steps of Restart. Unsaved edits are also shown.
Ctrl+C and SIGTERM bypass the dialog and request shutdown immediately.

Backend shutdown stops admission and polling, closes shells and captures, and
terminates/reaps its CLI processes. CLI helpers get one second to exit before
forced termination. Cleanup is bounded to five seconds plus one second for HTTP
draining; a deadline failure is reported. Shutdown never issues stack Stop or
Down. Deployed VMs and completed changes remain; interrupted operations can
leave partial changes, so inspect live state before retrying. Jobs and output
remain in memory only.

Closing a browser tab, or desktop connected with `--backend`, leaves that
independently owned backend and its operations running. Abandoned shells expire
after ten minutes and captures after sixty seconds without requests. Ctrl+C
inside a VM terminal affects its foreground command; `exit` closes that shell.

Operations are serialized per backend; external CLI
operations and other backend instances still rely on vmctl's own coordination.

API and dependency boundaries:

| Crate | Responsibility |
| --- | --- |
| `crates/api` | Shared Serde request/response types; no server, GUI, or process dependencies |
| `crates/server` | HTTP API, vmctl adapter, polling, library, command jobs; owns backend dependencies |
| `crates/vis` | Shared UI and HTTP client; depends on `api`, never on `server` |
| `crates/web` | Wasm entry point; depends on `vis`, never on `server` |
| `crates/cli` | Native composition root; starts the backend and UI or connects to an existing backend |

The backend exposes `GET /api/snapshot`, `POST /api/stacks` with `{"path":"..."}`,
`GET /api/stacks/{id}/manifest`, and `POST /api/stacks/{id}/actions` with
`{"action":"up"}` (or `stop`, `restart`, `down`). `POST /api/stacks/{id}/apply`
accepts `{"yaml":"...","expected_revision":"..."}` to validate, save, and restart.
The expected revision comes from the snapshot and protects against host-file edits.
IDs come from the snapshot.
It uses public CLI commands, not vmctl's private database. VM/device/volume
reads use JSON; stack discovery and network listing currently adapt vmctl's
text tables with checked headers. Changes to those CLI formats need adapter
updates. Network observation is inventory/export status; topology is declared intent.

Verification:

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
just web-check
just web-build
python3 scripts/test_run_web.py      # supervisor signals and startup failures
uv run scripts/check_editor_live.py  # editor controls and interactive PTY fixture
uv run scripts/check_state_drift.py  # edit, drift, apply/restart, and runtime-only resources
uv run scripts/check_host_file.py    # external YAML saves, automatic reload, and draft conflicts
uv run scripts/check_network_ui.py   # capture, search/filter, pause, and tab switching
uv run scripts/check_docking.py      # redocking, split shells, focus, maximize, and capture
uv run scripts/check_terminal_lifecycle.py # exit cleanup, same-VM splits, close, and connection races
uv run scripts/check_terminal_clipboard.py # real browser clipboard, large paste, and split focus
uv run scripts/check_terminal_clipboard_native.py --display :97 # xdotool/xclip on a disposable X11 display
python3 scripts/check_network_capture.py # real plain + VXLAN curl in disposable namespaces
python3 scripts/check_guest_capture.py   # native NIC direction, lengths, and worker cleanup
```

## Live network traffic

Open a connected stack in the editor, choose **Network** in the bottom panel,
and click **Start capture**. Capture covers every observed network attached to
the stack, including runtime NICs that are absent from the draft. It continues
while you use **Terminal**, select nodes, hide the panel, or filter the table.
Run a server in one VM and `curl` its network address from another VM to see
request and response traffic light up their graph connections.

- Capture observes each runtime TAP independently and attributes its direction
  to the attached VM, including native-device interfaces with empty or guest-changed
  MACs. A packet crossing two observed attachments appears twice: once at each
  endpoint. Coverage counters are per attachment, not deduplicated network totals.
- Native Ethernet bindings without a runtime TAP use a temporary guest packet
  observer through `vm shell`. The interface must uniquely match the binding's
  configured MAC; the guest needs Python 3 and passwordless `sudo` for its raw
  packet socket. Plain TCP/UDP observations can match **Include related traffic**
  and animate the host-to-device link under a VNI filter. Guest observations use
  backend arrival times to avoid guest clock drift; NIC offloads may combine
  packets. If packet observation fails, coverage explains why and falls back to
  guest NIC counters. These **NIC counters** rows have no VNI or peer identity;
  VNI/IP filters exclude them. Missing SSH, `ip`, or a unique MAC match makes
  fallback unavailable. Counter resets establish a new baseline.
- Native-device edges animate only their measured binding. DPU uplinks use TAP
  packet observations; host-to-device links use guest observations. No traffic is
  propagated through an unobserved internal device path or attributed to another
  device port merely because it shares the same device.

- The table shows directional, one-second flow summaries: time in UTC, network,
  source/destination, protocol, VNI, packets, and bytes. **Search** matches all
  space-separated terms across VM names, MACs, inner/outer IPs, ports, protocol,
  network, and VNI. Network/protocol menus and the VNI field combine with search.
  These filters also narrow the graph animation, without narrowing collection.
- **Include related traffic**, beside the VNI filter, also shows plain TCP/UDP
  observations matching the inner IPs, ports, and protocol of captured VXLAN
  traffic, in either direction, within two seconds. It is off by default. A
  match must identify a single VNI across all retained observations, before
  applying view filters; conflicting VNIs leave the plain traffic unassigned.
  Related rows show `~5001` and share that VNI's pulse color in VNI mode. Row
  details and pulse tooltips identify the association as **Related VNI**. Copied JSON
  preserves `vni: null` and adds `related_vni` with the associated VNI and the
  evidence flow ID. Pausing freezes table associations with the log; capture and
  graph rates continue. Evidence is bounded by capture retention and is never
  learned from inferred matches. This follows connections, not application
  dependencies: NAT, separate storage connections, missing captures, or tenant
  address overlap can prevent or confound matching. NIC counters, fragments,
  and traffic without TCP/UDP endpoints remain unassigned.
- **Pause log** freezes the table for inspection while capture and animation
  continue. Click a row for endpoint details and **Copy row**, or use **Copy
  results JSON** for all matching retained rows. **Clear log** hides earlier
  rows without stopping capture. **Stop capture** keeps the table available.
- **Coverage / VNIs** lists every capture target, its bridge, status, counters,
  and VNIs seen in the last 60 seconds. Click a network or VNI to filter. Errors
  and unavailable namespaces are shown explicitly. Normal inventory refreshes
  update capture targets and VM attribution when the stack's runtime NICs or
  namespaces change; newly running networks are picked up automatically.
- Thin graph connections swell into small, rounded nodules that flow along the
  cable itself. Smooth shoulders join each nodule to the line, with no glow,
  outline, trailing streak, or offset lane. They shrink when zooming out, with
  a small visibility floor. Size, density (up to eight per directional stream),
  and speed increase with observed bytes
  per second on a shared logarithmic scale; hover for directional bytes/s and
  packets/s. Animation speed conveys activity, not measured latency. Incoming
  and outgoing traffic stay separate, including simultaneous requests and
  responses. The global **Pulse color** control beside the capture controls in
  the Network panel switches between **Network** (the default) and **VNI** in
  one click. Network matches pulses to their network lines, including VXLAN.
  VNI assigns each observed VNI its own color across all networks, matching
  its traffic-panel labels. Assignments stay stable when filtering or when new
  VNIs arrive; colors are checked for duplicates in both themes. Packets without
  a VNI are gray in VNI mode, except related traffic when explicitly enabled.
  Gray is reserved for unassigned packets. Switching
  colors preserves pulse positions and capture, and the mode is remembered
  across stacks and sessions. Hover or filter by VNI for details. Pulses follow
  route corners and stay readable at every zoom. Activity
  eases in over about two seconds and drains over about six seconds after traffic
  stops, capture closes, or telemetry goes stale, without resetting pulse
  positions. Removed attachments drain along their last path. Selecting a resource
  shows traffic only on highlighted links; clearing selection restores all pulses.
  Hover rates show
  current observations separately from the afterglow. Hidden resources and
  connections stay hidden, and network focus is supported.

The Linux backend starts a small built-in capture worker in each vmctl network
namespace using `nsenter` (from util-linux). The worker reads Ethernet frames
through an AF_PACKET socket and holds a temporary promiscuous membership on the
bridge so forwarded unicast is visible. It uses vmctl's existing user namespace;
the app does not invoke host sudo or change host permissions. No tcpdump installation
is required. Namespace ownership or access failures appear in coverage. Closing
the capture releases its socket membership. Changing document/backend closes
the capture; abandoned sessions expire after 60 seconds without polling.

Native guest observers stream the same bounded frame prefixes over vmctl's
out-of-band vsock SSH transport, so collection does not add traffic on the NIC
being observed. They create no files or persistent services, and do not change
guest networking. A stdin heartbeat stops an observer within ten seconds if
its backend connection disappears, including while idle or blocked on output.

Only decoded metadata is retained, with a maximum 256-byte frame prefix read
for decoding. HTTP bodies, credentials, and packet payloads are not stored or
returned. Supported metadata includes Ethernet, up to two VLAN tags, IPv4/IPv6,
TCP/UDP/ICMP, ARP, and VXLAN on UDP ports 4789 and 8472. Fragmented IP traffic is
labeled without guessed ports; deeper or truncated headers may be undecoded.

This is an observation tool: absence of packets does not prove that a path is
blocked, and seeing a VNI does not inventory all permitted VNIs. VXLAN rows show
inner IPs/ports plus outer addresses in row details. VM labels identify the
**outer Ethernet endpoints on the captured bridge**; the graph does not invent
an end-to-end route through switches or DPUs. Unknown endpoints remain visible
in the log and only identifiable attachments animate. Shared networks can
include traffic from other stacks. Counts are per bridge observation, not
deduplicated application bytes or a lossless audit; kernel capture loss is not
currently reported.

Each capture retains the latest 2,048 flow buckets and reports evicted rows;
the UI polls every 400 ms and renders visible rows only. Recent VNI inventory is
bounded to 256 entries per network. The backend allows four concurrent captures,
each with up to 128 networks. A graph frame shows at most 128 recent flow
summaries. The authenticated API is `POST /api/stacks/{id}/network`,
`GET /api/network/{capture-id}`, and `POST /api/network/{capture-id}/close`.

### Generate a traffic show

[`scripts/traffic_show.py`](scripts/traffic_show.py) takes any running stack's
YAML and discovers its VMs, shared networks, and NIC MAC addresses using `vm`.
Open **Network → Start capture**, then run:

```sh
just traffic /path/to/stack.yaml
```

The recipe forwards all options to the script and uses `uv` to supply its
dependencies. You can also run `uv run scripts/traffic_show.py` directly.
It uses vmctl's current catalog, just like the launcher and ordinary `vm`
commands. Bring the stack Up there before generating traffic.

It uses `vm shell` to run temporary Python agents in the declared guests. Six
phases repeat for three minutes: shared-network fan-out, hub sweep, network chase,
storage bursts, a VXLAN rainbow (up to four VNIs, 5001–5004), and an all-links
finale. The patterns follow the discovered topology and attached volumes; no VM
names or rack layout are hard-coded. Traffic consists of UDP packets and small
HTTP transfers, including real kernel VXLAN encapsulation. Every shared network
participates in the finale.

Guests need Linux, Python 3.8+, `iproute2`, passwordless `sudo`, and kernel VXLAN
support. Every declared VM must be running and share a managed L2 network with
another declared VM. There are no guest package installations. `uv` supplies the
host's PyYAML dependency; `python3` also works when PyYAML is already installed.
The script adds temporary benchmark addresses in `198.18.0.0/15`, refusing to
overlap existing guest addresses/routes. It temporarily listens on UDP 49000 and
TCP 49080, and uses UDP 4789 for VXLAN. Allow those ports in guest firewalls if
needed. Existing addresses remain in place; temporary addresses, tunnels, and
interface-up changes are undone on normal exit, Ctrl+C, or a lost shell connection.
As with other guest processes, a forced guest kill/crash cannot run cleanup.

Use `--dry-run` to inspect the plan, `--duration 60` for a shorter run,
`--phase-seconds 5` to speed up the sequence, or `--no-vxlan` for UDP pulses on
guests without VXLAN support. `--pps` controls UDP packets per second per active
peer (default 200, maximum 1000), with 1,200-byte UDP payloads. HTTP is limited to
one request per second per VM. Use `--pps 20` for a quieter show or `--pps 500`
for heavier traffic.

## Editor

Start with the [numbered vmctl and networking tutorial](examples/README.md).
The bundled `--demo` opens its two-machine [first LAN](examples/01-first-lan/README.md).

```sh
cargo run -- --demo
cargo run -- /path/to/stack.yaml
cargo run -- --file /path/to/stack.yaml
cargo run -- --new
```

Rust 1.95+ and a native graphics/display environment are required. Loading,
editing, and drawing work without `vm` installed. **Validate** and **Export YAML**
require a compatible vmctl `vm` executable on PATH; use `--vm-bin /path/to/vm`
to choose one. Editing alone does not deploy resources; use the editor toolbar
to apply the current model and restart the connected stack.

## Browser editor (WebAssembly)

The same editor runs entirely in your browser, compiled for
`wasm32-unknown-unknown`. It uses Rust 2024, eframe 0.36, wasm-bindgen 0.2.129,
and [Trunk 0.21.14](https://github.com/trunk-rs/trunk/releases/tag/v0.21.14)
to package a static site. No Node/npm build is required; offline editing needs
no backend service. Stack management connects to the launcher backend above.
The native app uses wgpu; the browser uses eframe's WebGL renderer for broad
browser compatibility.

```sh
just web-setup            # install the Wasm target and Trunk (once)
just web                  # optimized UI + backend at http://127.0.0.1:8787
just web-dev              # backend + rebuilding UI at http://127.0.0.1:8080
just web-ui               # frontend only; offline editor or independent backend
just web-check            # cargo check for wasm32-unknown-unknown
just web-build            # optimized static website in dist/
```

On Linux/NVIDIA, if traffic animation periodically pauses in Chrome, start the
app with:

```sh
just web-vulkan                  # build, start backend, and open the app
just web-vulkan /path/to/vm.yaml  # optionally open a stack
```

The launcher passes the connection URL automatically and uses a dedicated Chrome
profile with Vulkan enabled for ANGLE and Chromium's compositor. Use
`just web-vulkan --browser chromium` to select another Chromium executable.
Keep the terminal running; Ctrl+C stops the backend and any browser process it
started, leaving deployed VMs running. On the profiled RTX 6000 Ada system, this
avoided both recurring OpenGL context stalls and buffer-upload waits while retaining the
same pulse renderer. It is a graphics-backend workaround for this configuration,
not a requirement for other systems. See the
[traffic performance evidence](docs/traffic-performance.md#graphics-backend-fix).

Without `just`, run `rustup target add wasm32-unknown-unknown`,
`cargo install --locked trunk --version 0.21.14`, then `trunk serve` or
`trunk build --release` from the repository root. Trunk selects the dedicated
`crates/web` entry point and manages the matching wasm-bindgen CLI. The committed
Cargo lockfile is used by the build; native process and filesystem dependencies
are excluded from the browser target.

- Drop one `.yaml` / `.yml` stack onto the editor, or use **File → Open YAML…**.
  Files are read locally and never uploaded to a server. UTF-8 files up to
  16 MiB are supported. Invalid input leaves the current document intact.
- Edit, arrange, focus, filter, undo, and switch themes as in the native editor.
  Opening a new stack resets its layout and selection. Unexported edits prompt
  you to download, keep editing, or discard before replacing the document.
- **File → Download YAML** (Ctrl/Cmd+S) downloads the current draft. **File → Topology JSON**
  downloads the complete topology. **Export diagram…** downloads SVG, PNG, or
  Mermaid; SVG/PNG preserve the current layout, visibility, focus, and theme.
  Browser download settings control the save location.

Browser YAML downloads retain relative build/firmware paths and omitted stack
names exactly as represented in the document. The browser cannot inspect
neighboring files, infer the source directory's stack name, or run `vm stack
validate`. Set an explicit stack name when needed, keep downloaded YAML beside
its referenced assets, and validate it with vmctl before deployment. Download
messages confirm that the browser was asked to save, not that a save completed.
Documents are kept in memory; only the color theme persists across reloads.

Deploy the contents of `dist/` to any static HTTP(S) host that serves `.wasm` as
`application/wasm`. The default relative public URL supports subdirectory
hosting; alternatively use `just web-build --public-url /vmctl-viz/`. Serve the
files over HTTP(S), rather than opening `index.html` with a `file://` URL.

Browser smoke test (requires Python and `uv`):

```sh
just web-build
uv run --with 'playwright>=1.64,<2' playwright install chromium
uv run scripts/check_web.py
```

The test serves the built site beneath `/dist/`, exercises the actual picker,
drag-and-drop, editing/replacement flow, all five download formats, and the
large NICo/DPF example. It checks for browser errors and unexpected network
requests and saves screenshots/downloads in `artifacts/web-check/`. Use
`--browser /path/to/chromium` to reuse an installed browser. Unit/regression
checks remain `cargo test --workspace` and `just web-check`.

`just web` and `just run` use optimized builds for
interactive performance. Use `just web-dev` or `just run-dev` for unoptimized
debugging builds; the browser renderer also performs synchronous WebGL error
checks in debug mode. Direct Cargo runs still need `--release`. See
[graph performance](docs/graph-performance.md) for profiling commands and the
NICo/DPF pan/zoom investigation, and [live traffic performance](docs/traffic-performance.md)
for capture, flow-search, and traffic-animation profiling on a running stack.

## Just shortcuts

With `just` installed, run these commands from this checkout:

```sh
just                       # list available targets
just build                 # build the workspace (or: just build --release)
just clean                 # remove Cargo build outputs
just run /path/to/stack.yaml # desktop app
just web /path/to/stack.yaml # browser app + backend
```

These targets build automatically. `just run` forwards extra arguments to the
desktop app; `just web` forwards them to the backend.

The [tutorial course](examples/README.md) contains ten independent labs, from
an isolated VM through a working office application. Prepare the shared image
once, then run a lesson and open its manifest:

```sh
examples/prepare.sh --bootstrap
examples/01-first-lan/run.sh
just run examples/01-first-lan/vm.yaml
# Or launch the browser app and backend:
just web examples/01-first-lan/vm.yaml
```

The UI joins the deployed stack. Start capture and follow the lesson's traffic
and fault exercises. For 01–03, `run.sh` performs guest configuration explicitly;
if starting through **Apply & restart**, run the adjacent `configure.sh` afterward. Lessons
04–09 use derived images with first-boot configuration. `--demo` loads the
first-LAN manifest for editing without starting VMs.

The [remaining curriculum](examples/ROADMAP.md) specifies lessons 10–27,
including VLANs, BGP, VXLAN/EVPN, multi-host labs, PXE, devices, and infrastructure
platforms. [Validation notes](examples/VALIDATION.md) distinguish tested behavior
from host requirements. Run `just examples-check` for static validation or pass
`--live` for the complete boot/verify/cleanup workflow.

The previous topology-only examples now have dedicated regression fixtures under
[`tests/fixtures`](tests/fixtures/README.md). Existing deployed stacks can still
be inspected or removed by name in their original vmctl catalog.

## Editor workflow

- Use **View → Light mode / Dark mode** to switch between warm ivory
  and charcoal [Gruvbox-inspired](https://github.com/morhetz/gruvbox) palettes.
  Text, controls, and topology colors adapt together, with stronger borders and
  accents adjusted for contrast. The editor remembers your choice on restart.
- Use **+ Add resource** for VMs, networks, native devices, volumes, and legacy
  image builds. Click a resource in the list or graph to edit it.
- Click a resource section's heading to collapse or expand it. Each section and
  resource row has two icons on the right: a **node** to show or hide resources,
  and **connected dots** to show or hide their incoming and outgoing connections.
  Section controls apply to every resource in the group, even while collapsed.
  A slash means hidden; a small dash below a section icon means mixed visibility,
  and clicking it shows all. Hiding nodes recalculates the layout; hiding connections
  keeps nodes and their positions in place. A connection stays hidden if either
  endpoint hides it.
  Hidden resources remain in the sidebar so they can be shown again; the YAML is unchanged.
- Clicking a sidebar resource shows, centers, and zooms to it in the graph.
  Clicking a graph resource selects its sidebar row, expands its section, and
  scrolls the row into view.
- Selecting a resource keeps it and its directly connected resources clear while
  fading unrelated resources and connections. Click empty canvas to clear the
  selection and restore the full topology's brightness.
- Property forms come from JSON Schema derived from the Rust types. They expose
  every field in the supported stack schema, including image builds/arguments,
  firmware, SMBIOS, device bindings/lifecycle grants, NICs, volumes, publications,
  environment values/references, probes, dependencies, and power targets.
- Optional-field checkboxes distinguish an omitted field from an explicit value.
  In format 0.6, unset `nics` means a default NIC; a set, empty list means no NICs.
  Lists support add, remove, and reordering; map entries support add, rename, and
  remove. Reference pickers suggest resources while allowing external names.
- Rename updates explicit references. Deleting an attached resource is blocked
  with the referencing VM's name; remove that attachment first. **Undo/Redo**
  restore document changes. Ctrl+Z/Ctrl+Y work outside text inputs, which retain
  their own editing shortcuts.
- **Compact networks** is the default rendering mode. Each network uses its attached VM with the largest total managed NIC count
  (including repeated NICs and native-device uplinks) as its hub. Ties use node
  ID order. Other members draw individual cables directly to that VM, with a
  distinct color for every network, instead of a separate network band.
  An ungrouped hub goes in the upstream tier only when it leads a network with
  a member inside a rack group. Upstream hubs sit above the racks in descending
  NIC-count order; leading a singleton network does not qualify. Other hubs
  anchor the top of each rack. Rack groups follow power targets and device
  bindings recursively in both directions, including every node sharing a
  device. Each connected group gets a labeled box, including its network hubs;
  standalone nodes remain unboxed. Hosts sit beside their DPUs, with BMCs directly
  below their power targets and shared devices immediately below the pairs.
  Compact cards and local spacing replace the former global role rows.
  Boxes and their hubs prioritize descending NIC count from left to right,
  keeping each rack intact even when its hubs have different NIC counts.
  Groups stay together even when their network memberships differ. Other
  resources sit near their owners, outside the rack boxes. Editing power targets
  or device bindings recomputes the groups.
  Egress remains below the other resource cards. Group proximity takes precedence over NIC
  ordering within a group. Placement expresses ownership and proximity, not hop counts.
  Port ordering follows neighboring nodes, and cables use separate tracks and
  rounded elbows, with links between hubs above the rack tops. The hub has no self-cable;
  networks with no member VMs remain as compact cards. Host links also connect
  through the hub. This only changes the drawing, never the declared topology
  or NIC numbering. These hubs are layout anchors selected by a heuristic;
  they do not establish that a VM forwards traffic or provides the network.
- Choose **Network buses** in the topology toolbar to draw networks shared by
  two or more VMs as distinct bars below all resources. **Show all networks**
  also reveals single-VM networks as normal cards beside their VM, and empty
  networks as bars. Membership counts distinct VMs, including when a VM has
  multiple NICs on the same network. External networks follow the same rules.
  Cards become bars when a second VM attaches; single-VM cards move with their
  VM or rack. Every visible NIC connects to its declared network, with no VM
  standing in for the network. Card positions, rack groups, upstream tiers, and drag
  constraints stay the same as in the compact view. Bars follow cards downward
  and stay separate; drag a bar down to add spacing before it. **Layout** resets
  that spacing. Switching modes preserves selection, resource/link visibility,
  network colors, and captured traffic; network focus works identically in both.
  SVG/PNG exports use the selected mode. New documents start in the compact mode.
- **Show depends on** in the topology toolbar toggles declared VM dependency
  links. It is off by default. SVG/PNG exports follow this setting.
- Click a cable to inspect its network; double-click it to focus that network.
  Networks are also available in **Resources**, including networks with only one
  member. **Focus network** arranges members inside a network rectangle. NIC
  labels beneath each VM preserve its connections to other networks; click a
  label to inspect that network or double-click to focus it. **All topology**
  restores the overview's layout and camera. Hover cables for their endpoints
  and configured attachment values.
- Drag cards, rack group headers, or network headers, pan empty canvas, scroll
  to zoom, or use **Fit/Layout**. Dragging a rack header or member moves the whole
  rack; racks containing network hubs stay anchored to the top row. Dragging only changes the drawing, never network membership.
  A focused network's header moves all its member cards together. **Layout**
  rearranges the current view. Resource kinds have different geometry, icons,
  and labels, as well as colors. Select cards for details in **Properties**;
  NIC dots and connection labels show attachment values on hover.
  **YAML preview** shows the current document.
- Set an output path and select **Export YAML** (Ctrl+S). The editor runs
  `vm stack validate -f` on a temporary file in the destination directory, then
  atomically creates the requested file. Existing files are never overwritten.
  Relative build/firmware paths and an implicit stack name retain their meaning
  when exporting to another directory. Validation errors leave the draft intact.
- Use **Export diagram…** in the topology toolbar to save **SVG**, **PNG**, or
  **Mermaid** (`.mmd`/`.mermaid`). SVG and PNG include the full current drawing,
  preserving dragged positions, link visibility, network focus, and the color theme. Camera zoom,
  selection fading, search highlighting, and the dot grid are omitted. SVG text
  is converted to vector outlines for portable viewing. PNG defaults to 2× scale
  (adjustable from 0.25× to 4×, limited to 64 megapixels).
  Mermaid includes the complete topology with resource kinds and connection labels,
  including parallel NICs; its renderer chooses the layout. Diagram exports do
  not require vmctl or mark the YAML draft as saved. Existing files are never overwritten.

**Export changes formatting and does not preserve YAML comments.** Host environment
references stay references; their values are never resolved. The editor preserves
schema values, including optional defaults and explicit empty NICs, but canonicalizes
empty default collections and null optional fields. Unknown fields fail at import
so a newer field cannot silently disappear on export.

## Topology semantics

| Resource | Visual | Meaning |
| --- | --- | --- |
| VM | Server card with a rack icon | Declared machine, without invented runtime values |
| Network | Layout anchor in compact mode; shared bottom bar in bus mode (Show all adds single-VM cards and empty bars); enclosing rectangle in network focus | Owned L2 network; aliases use actual network identity |
| External network | Layout anchor in compact mode; double-outline bar or focus rectangle | Declared external network or undeclared reference |
| Device | Chip with pins | Native device declaration; edges identify binding/port |
| Volume | Cylinder | Persistent volume with read/write attachment edges |
| Image | Stacked sheets | Format 0.1 top-level image build |
| Host interface | Connector | Required host interface from a network's `link` |
| Egress | Rounded capsule with an arrow | Separate host-mediated egress for one VM |
| Missing reference | Red warning card | Incomplete draft reference to fix before export |

NIC slots follow list order. Dependency and power-control edges have arrowheads.
Static connections describe manifest relationships. Animated pulses describe
captured traffic mapped to declared NIC attachments; direction and throughput
do not establish an end-to-end route, successful delivery, or propagation latency.
The overview draws each VM once, including VMs attached to several networks.
Network focus shows only the selected network's member VMs and their NICs;
other resources remain accessible in the resource list. Empty networks remain
selectable, and VMs with no managed NICs remain visible in the overview.
Image defaults, device package port inventories, host interface availability, and
runtime addresses are not discovered. The canvas describes declared intent;
`vmctl` remains the authority for deployment semantics. The demo's package and
interface names are illustrative and are not guaranteed to exist on your host.

## Headless commands

```sh
cargo run -- stack.yaml --validate
cargo run -- stack.yaml --export /tmp/new-stack.yaml
cargo run -- stack.yaml --dump       # topology JSON
cargo run -- --schema                # full generated JSON Schema
cargo run -- stack.yaml --export-diagram topology.svg
cargo run -- stack.yaml --export-diagram topology.png --png-scale 3 --diagram-theme light
cargo run -- stack.yaml --export-diagram topology.mmd
```

Headless diagram exports use the complete topology's default layout and a dark
theme. They run without a display or GPU; use `--diagram-theme light` for a light
SVG or PNG. Mermaid uses the viewing application's theme.

The headless editor commands do not deploy resources. Their only vmctl subprocess
is the local-only `stack validate` command. Validation has a configurable deadline
(`--timeout 20`) and runs off the GUI thread.

## Workspace and schema coverage

- `crates/core`: strongly typed wire schema, document transactions/history,
  topology projection, path-aware validation and export; no GUI dependencies.
- `crates/vis`: generated property forms, resource-specific canvas rendering,
  interaction, and native window.
- `crates/cli`: file/demo/new document selection and headless commands.

The schema mirrors vmctl formats **0.1–0.6**, initially checked against vmctl commit
`2913a371e6cacdd87382cd9c13180df537da7cf3`, with device parameters, native device
network attachments, hugepage backing, and 33 NIC slots supported from
`nico-fabric-demo` at `976cb198`. `schema.rs` is the single source for
Rust deserialization and the property UI. `vm stack validate` checks cross-field,
format, path, probe-provider, and reference rules before export. Syntactically
well-typed but semantically incomplete drafts can be edited before validation.
The prototype does not automatically follow future vmctl schema changes.

## Checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
VMCTL_BIN=/path/to/vm cargo test -p vmctl-viz-core --test editor -- --include-ignored
cargo run -- --demo --quit-after 5    # native renderer smoke test
python3 scripts/check_schema.py /path/to/vmctl  # use the compatible branch above
python3 -m unittest discover -s scripts -p test_traffic_show.py
```

Tests cover full-schema round trips, unknown-field rejection, union forms,
version-specific NIC defaults, network aliases, device/volume/dependency edges,
missing references, CRUD/rename/undo, moved export paths, and failed/no-clobber
exports. The opt-in test exports through real vmctl and compares topology with its
normalized output. The schema coverage script compares 80 YAML fields across 19
upstream Go structs plus the custom probe mapping. See [architecture](docs/architecture.md) for boundaries and
remaining prototype work.
