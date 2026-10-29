# NICo + Netris: VPC-isolated NFS

A paced recording against the retained lab on Spark 5
(`spark5-shared`, `dt-admin@100.87.147.58`).
It reuses the working allocations, reads both controllers, and proves storage
access with two tests: a sustained read stream and a blocked connection burst.
It does not provision or release instances, change VPC membership, or disturb
existing NFS mounts.

## Story

The colleague's outline describes a tenant frontend calling Netris first for
networking, then NICo for compute, and attaching DPU-less storage through Netris.
This recording starts after those allocations exist. There is no separately
implemented Tenant API frontend in this scenario, and its GETs must not be
narrated as provisioning calls. The retained lab has one NICo tenant account and
two VPCs; the demonstration establishes data-plane VPC isolation, not independent
customer authorization. Its DPUs and switches are virtual lab resources.

| Phase | Visible evidence | Duration |
| --- | --- | --- |
| Context slide | VPC membership, controller configuration, expected results | At most 5 seconds |
| Full graph | Entire topology; Host 1 / VNI 3, Host 2 / VNI 8, storage-2 | 2 seconds |
| Same-VPC reads | Three parallel `dd` readers; storage-2 → Host 1 | 20 seconds traffic; 4 seconds result |
| Test 2 slide | Host 2 is in another VPC; connections and mount should fail | 7 seconds |
| Cross-VPC burst | 128 parallel NFS connection attempts; no successful connections or mount | 20 seconds traffic; mount check; 6 seconds result |

Controller checks, terminal setup, gateway checks, the fresh mount, test-file
creation, and capture readiness finish before `recording.start`. Both traffic
commands wait for an explicit scenario `terminal.send` to start. A screenshot
barrier ensures the entire graph has rendered before the first video frame.
The start inputs use `focus: false`, keeping the graph maximized during traffic.
There is no third test or on-camera provisioning/setup sequence.

FFmpeg composites full-screen slides and places chapter labels above the app in
the video; the app UI and screenshots stay unannotated. Scenario YAML supplies
every label and cue. Holds
show their remaining seconds in the playback bar. Subtitles list the request
path in order: Host → DPU → ToR 1 → ToR 2 → Storage 2. The blocked result ends
with “Storage 2 not reached.” Both traffic scenes maximize
Topology, isolate the request's explicit focus set, color by VNI, and include
related untagged flows. The intro retains the full graph. Each traffic scene uses
`view.select` with `others: hide` for its host, DPU, shared mlx5 device, both ToRs,
Storage 2, and their data networks. Controller, BMC, power, management, and the
other host's resources are hidden. The blocked scene keeps Storage 2 visible as
the intended destination; animation still requires observed traffic.
Use `others: dim` to retain the full layout with the remaining resources faded.
The YAML steps `focus-host1-request` and `focus-host2-request` define these
sets. Change their `resources` lists to show a different request path.
Packet assertions require observed tagged packets:
VNI 3 responses from storage-2 to Host 1, and VNI 8 requests from Host 2 on
`tor-link`. Related traffic alone cannot satisfy those assertions.

The cross-VPC scene selects both VNIs (`vni: [3, 8]`) and each scene filters by
both endpoint IPs. The terminal's TCP and mount results establish blocked access;
an absence of animated packets alone does not. A blocked TCP handshake cannot
issue NFS file-read requests. Test 2 therefore generates real connection attempts
to the NFS port, at up to 256 new connections per second, for a bounded window.
The visualization shows observed attachments without inferring a firewall rule
or inventing a drop animation. Named `network.snapshot` steps retain the
unfiltered evidence before, during, and after the tests.
Each packet assertion counts increments from its named pre-workload snapshot.
Terminal expectations explicitly match tracked command output, excluding the
echo of submitted scripts.

The live assignments intentionally preserve the lab's prior storage swap:

| Compute | Tenant prefix | VNI | Storage |
| --- | --- | --- | --- |
| Host 1 | `10.123.0.8/29` | 3 | storage-2, `198.18.250.20` |
| Host 2 | `10.123.0.16/29` | 8 | storage, `198.18.250.10` |

The recorded negative test is Host 2 → `198.18.250.20`. A healthy own-gateway
probe is required first. Connection refusal, authentication failure, or a generic
mount error cannot pass as network isolation. Test 1 creates a unique 512 MiB
file and runs three parallel `dd if=... of=/dev/null bs=1M iflag=direct` loops.
Direct I/O avoids satisfying repeated reads from the client's page cache; the
terminal reports completed GiB and throughput. File creation and reads run as
UID 1000 on the root-squashed export. Each workload has a time limit, owns its
children, and reaps them before removing its own file and mount. Existing
workloads and mounts are left running.

The scenario waits for Test 1's successful exit, `Test I/O STOPPED`, and
`Test mount REMOVED` before starting Test 2. It removes only its unique file
and mount. Connection attempts are bounded to 128 concurrent sockets, at most
two new attempts per worker per second, with one-second connection timeouts.
`inspect.py` provides read-only process, mount, and socket diagnostics through
a scenario terminal. Preparation fails if the old `netris-dd-three-*` reader
workload is present; the scenario never stops an unrelated workload.

## Build and run

The demo runs entirely through scenario actions. Preparation remains in the
event log and terminal transcripts even though it precedes recording. Every
controller read, gateway check, NFS operation, capture, workload start, and
assertion is a scenario step. `terminal.run.file` sends the checked-in Python
code through the real guest terminal; scripts are retained with the run.
The Netris script reads its existing bootstrap credentials, and the NICo script
reads its installed Keycloak realm. Neither prints authentication material.

`build.py` preserves the complete scenario: its steps, assertions, framing,
chapter labels, and pauses. `networks.json` preserves the verified lab mapping
(resource IDs and addresses, never credentials). The adjacent Python scripts
contain the controller checks, NFS tests, and workload inspection.

Build runnable YAML and bundled scripts using an existing local copy of the
deployed stack manifest:

```sh
python3 examples/scenarios/netris/build.py \
  --source /path/to/stack/vm.yaml
```

The default destination is `examples/scenarios/netris/output/`, which is ignored
by Git. Override it with `--output`; use `--networks` to supply a different
verified mapping. The manifest, backend token, and generated recordings remain
local. Adjust the generated `scenario.yaml` to change the recording's slides,
labels, or pacing without changing the app. A `slide` takes `title` and `body`,
or an `image` path to a prepared PNG. Follow it with `hold` for reading time and
`chapter` to return to the app. See [full-screen slides](../../../docs/scenarios.md#full-screen-slides).
Edit `build.py` to preserve slide changes across rebuilds.

Then start vis and the scenario. The launcher wrapper starts the app; it performs
no infrastructure operation. Connection tokens are off by default.
FFmpeg, Xvfb, and a Vulkan/OpenGL renderer are required on the recording host.
The wrapper records headlessly by default on a private display. It never takes
keyboard focus or opens a window on your desktop. Mesa software rendering works.
Use `--xvfb /path/to/Xvfb` for a custom Xvfb executable.

```sh
python3 examples/scenarios/netris/run.py \
  examples/scenarios/netris/output/scenario.yaml \
  --bin target/release/vmctl-viz
```

Add `--token-file /path/to/backend.token` when the backend requires a token.

Use `check.yaml` for a live rehearsal without video or timed holds. Use `live.yaml`
with `--interactive` to start paused on the desktop for a presenter. **Break**, **Next**, and **Continue** remain
available. Add `"break": true` to a step for a presenter checkpoint. Timed holds
and on-camera workload and mount waits remain in the raw recording.
The scenario runs fullscreen at 2560×1440 with UI scale 1.5. It captures the
private display continuously at 60 FPS and downsamples the final video to 30 FPS.
The app uses Mesa CPU rendering on the virtual display, avoiding slow GPU
presentation copies. Actual capture and rendering rates are retained in the report. Both sidebars stay closed;
the terminal uses 42% of the workspace when showing results. Traffic scenes
center and fit the selected request topology in the maximized panel.
Each terminal waits for a tracked `stty -echo` command before receiving scripts.
`defaults.terminal_clear: true` clears before every command, including Python
scripts. All framing, panel changes, commands, and pauses are scenario actions.

The runner uses `--scenario-backend-source` to identify the remote stack while
retaining a local source snapshot. This requires the scenario-tooling change
included with this demo; the retained lab runs backend release `bab0533`.
The defaults select `http://100.87.147.58:8787` and the retained lab's exact
manifest path. Both can be overridden through the runner arguments.

Each run creates `result.json`, `events.jsonl`, screenshots, transcripts, script
copies, and (when enabled) `video.mp4` in its own directory under `recordings/`.
The generated scenario configs are JSON-formatted YAML, accepted by the scenario runner.
`controller.py` rejects VNI, readiness, or storage-membership drift. The recorded
mapping is specific to this lab; verify a new deployment through scenario steps
before changing that mapping.

## Suggested narration

1. “Host 1 and Storage 2 share VNI 3. Host 2 is in VNI 8.”
2. “Host 1 reads Storage 2. Three parallel dd readers continuously pull data.
   Direct I/O keeps these reads on the network. Watch the returning data stream.”
3. “All readers have stopped and their temporary mount is gone.”
4. “Host 2 tries to connect to Storage 2. Its connection attempts enter the fabric
   but do not reach Storage 2. No connection or mount succeeds.”
