# NICo + Netris: VPC-isolated NFS

A paced recording against the retained lab on `dt-admin@100.87.147.58`.
It reuses the working allocations, reads both controllers, and proves storage
access with an allow / block / allow sequence. It does not provision or release
instances, change VPC membership, or disturb existing NFS mounts.

## Story

The colleague's outline describes a tenant frontend calling Netris first for
networking, then NICo for compute, and attaching DPU-less storage through Netris.
This recording starts after those allocations exist. There is no separately
implemented Tenant API frontend in this scenario, and its GETs must not be
narrated as provisioning calls. The retained lab has one NICo tenant account and
two VPCs; the demonstration establishes data-plane VPC isolation, not independent
customer authorization. Its DPUs and switches are virtual lab resources.

| Phase | Visible evidence | Reading pause |
| --- | --- | --- |
| Two VPCs | Host 1 / VNI 3, Host 2 / VNI 8, storage-2 | 4 seconds |
| Allocations | Both NICo instances Ready; Netris storage membership | 4 seconds per controller |
| Same-VPC access | Fresh NFS mount, VNI-colored traffic during IO, readback checksum | 7 seconds traffic; 6 seconds result |
| Cross-VPC access | Host 2 gateway reachable, NFS TCP and mount blocked | 6 seconds |
| Availability recheck | Host 1 succeeds again against the same server | 8 seconds |

FFmpeg composites chapter labels above the app in the video; the app UI and
screenshots stay unannotated. Scenario YAML supplies every label and cue. Holds show their
remaining seconds in the playback bar. Traffic scenes clear node selection,
color by VNI, and include related untagged flows. A packet assertion requires
observed VNI 3 NFS traffic; related traffic alone cannot satisfy it.
The cross-VPC scene selects both VNIs (`vni: [3, 8]`), so the view does not
hide the storage-side VNI. The terminal's TCP and mount results establish
blocked access; an absence of animated packets does not establish it.
Each scene also searches for both its compute IP and storage IP, keeping
unrelated connections out of the comparison. Test 2 makes four bounded TCP
attempts while its path is maximized. A packet assertion requires an observed
Host 2 → storage-2 packet with VNI 8 on `tor-link`. The visualization follows
observed attachments; it does not infer a firewall rule or animate a drop.
Named `network.snapshot` steps retain the unfiltered evidence around test 2.

The live assignments intentionally preserve the lab's prior storage swap:

| Compute | Tenant prefix | VNI | Storage |
| --- | --- | --- | --- |
| Host 1 | `10.123.0.8/29` | 3 | storage-2, `198.18.250.20` |
| Host 2 | `10.123.0.16/29` | 8 | storage, `198.18.250.10` |

The recorded negative test is Host 2 → `198.18.250.20`. A healthy own-gateway
probe is required first. Connection refusal, authentication failure, or a generic
mount error cannot pass as network isolation. Both positive tests use a new mount
and a unique file, perform IO as UID 1000 on the root-squashed export, and remove
only that file and mount. Existing workloads and mounts are left running.
The traffic chapter runs a bounded 16-cycle write/fsync/read command asynchronously
through the scenario terminal, so the framed topology shows traffic while IO is
still running. The scenario waits for its exit and cleanup before continuing.
It checks `Demo I/O STOPPED` and `Demo mount REMOVED` before starting test 2.
`inspect.py` provides read-only process, mount, and socket diagnostics through
a scenario terminal. Preparation fails if the old `netris-dd-three-*` reader
workload is present; the scenario never stops an unrelated workload.

## Build and run

The demo runs entirely through scenario actions. It opens the four terminals
and confirms echo settings before `recording.start`; these preparation steps
remain in the event log. Controller reads and all isolation tests run on camera. There is no SSH command runner,
guest helper installation, preparatory API workflow, or external traffic
process. Every controller read, gateway check, NFS operation, capture, and
assertion is a recorded scenario step. `terminal.run.file` sends the checked-in
Python code through the real guest terminal; scripts are retained with the run.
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
local. Adjust the generated `scenario.yaml` to change the recording's labels
or pacing without changing the app.

Then start vis and the scenario. The launcher wrapper only reads an existing
connection token and starts the app; it performs no infrastructure operation.
FFmpeg, Xvfb, and a Vulkan/OpenGL renderer are required on the recording host.
The wrapper records headlessly by default on a private display. It never takes
keyboard focus or opens a window on your desktop. Mesa software rendering works.
Use `--xvfb /path/to/Xvfb` for a custom Xvfb executable.

```sh
python3 examples/scenarios/netris/run.py \
  examples/scenarios/netris/output/scenario.yaml \
  --bin target/release/vmctl-viz \
  --token-file /path/to/backend.token
```

Use `check.yaml` for a live rehearsal without video or timed holds. Use `live.yaml`
with `--interactive` to start paused on the desktop for a presenter. **Break**, **Next**, and **Continue** remain
available. Add `"break": true` to a step for a presenter checkpoint. Timed holds,
controller waits, and NFS timeouts remain in the raw recording.
The scenario runs fullscreen at 2560×1440 with UI scale 1.5. It captures the
private display continuously at 60 FPS and downsamples the final video to 30 FPS.
The app uses Mesa CPU rendering on the virtual display, avoiding slow GPU
presentation copies. Actual capture and rendering rates are retained in the report. Both sidebars stay closed;
the terminal uses 42% of the workspace. Traffic scenes center and fit the specified compute, DPU, switch, and storage
nodes in the maximized topology, with resource selection cleared.
Each terminal waits for a tracked `stty -echo` command before receiving scripts.
`defaults.terminal_clear: true` clears before every command, including Python
scripts. All framing, panel changes, commands, and pauses are scenario actions.

The runner uses `--scenario-backend-source` to identify the remote stack while
retaining a local source snapshot. This requires the scenario-tooling change
included with this demo; the recorded run used backend release `bab0533`.
The defaults select `http://100.87.147.58:8787` and the retained lab's exact
manifest path. Both can be overridden through the runner arguments.

Each run creates `result.json`, `events.jsonl`, screenshots, transcripts, script
copies, and (when enabled) `video.mp4` in its own directory under `recordings/`.
The generated scenario configs are JSON-formatted YAML, accepted by the scenario runner.
`controller.py` rejects VNI, readiness, or storage-membership drift. The recorded
mapping is specific to this lab; verify a new deployment through scenario steps
before changing that mapping.

## Suggested narration

1. “Two existing VPCs: Host 1 in VNI 3 and Host 2 in VNI 8. We will test access
   to the same NFS server from both.”
2. “NICo reports both compute instances Ready. Netris has storage-2 in VNI 3.”
3. “Host 1 creates a fresh mount, writes and flushes data, and verifies its
   checksum. These are live NFS flows, colored by VNI, with related traffic.”
4. “Host 2 reaches its own DPU gateway, but both the NFS connection and mount
   are blocked across the VPC boundary.”
5. “Host 1 succeeds again against that same storage server. The server remains
   available while cross-VPC access is blocked.”
