# Spark5: NICo + Netris configuration and testing

Use vmctl to run a simulated fabric with NICo and Netris. Configure two VPCs
through their APIs, then test storage access: Host 1 can read Storage 1 in its
VPC, while Host 2 cannot access it from the other VPC. The NFS tests remove their
temporary files and mounts when they finish.

## Story

| Scene | On screen |
| --- | --- |
| Two VPCs, one fabric | Full topology, compute hosts and their VNIs |
| NICo API | VPC inventory, then one visible `PATCH /instance/{id}` per host to set its VPC-backed interface |
| Netris API | VPC inventory, then `PUT /server-cluster/{id}` to ensure Storage 1 membership in VPC 1 |
| Applied fabric policy | ToR 2's actual VRF VNIs and separate import/export route targets |
| Storage export | Storage address, MTU and an export that permits both client addresses |
| Same-VPC reads | Host 1 reads Storage 1; full graph → highlighted path → path only |
| Cross-VPC attempts | Host 2 cannot connect to Storage 1 or mount NFS; the same three graph views |
| Storage recheck | Host 1 mounts again and reads another fresh file after the negative test |

The API scenes maximize Terminal and show the actual shell command before its
live, formatted JSON response. `bash -v` prints the exact source it executes;
it does not expand credentials into the command display. `curl` performs the
request and `jq` selects the two demo resources and the fields shown. Each
response and a fresh readback are validated. Host PATCH scenes report ACCEPTED
while NICo applies the request. A separate readiness scene waits for both
instances and interfaces to become Ready before traffic tests begin. The host calls reapply the complete, verified physical-interface
configuration using the VPC prefix ID. NICo does not accept a primary `vpcId`
change on an existing instance PATCH. The deployed OpenAPI schema supports
`interfaces[].vpcPrefixId`; the instance response shows its primary VPC ID.
These requests reapply the prepared lab’s network settings. HTTP failures, jq failures,
missing resources, changed VNIs or memberships stop the scenario.
The applied switch policy and NFS export retain their concise summaries.

The opening identifies the simulated lab and each controller's role. Captions
introduce VPCs and VNIs, explain the separate route targets, and connect each
API call to the host or storage being configured. During traffic, captions
follow the graph from the full topology to highlighted resources to the
selected path. Terminal summaries distinguish TCP connection attempts from
NFS reads and mount attempts.

Host 1 and Storage 1 (`198.18.250.10`) use VNI 3. Host 2 and Storage 2 use
VNI 8. Both recorded tests target Storage 1. Storage 2 keeps the storage subnet
advertised in VPC 2, allowing Host 2's requests to reach ToR 2 while Storage 1
remains isolated in VPC 1. Storage 2 has no test, export scene, or dedicated
terminal. The Netris PUT preserves the verified membership and all cluster tags.

[networks.json](networks.json) contains the two compute VPC mappings and their
verified storage membership. Both test destinations must be the same Storage 1
resource in VPC 1. All bindings are checked live before recording. These are
two VPCs under one tenant account; this demonstrates data-plane isolation,
not customer API authorization.

Both traffic windows begin with the entire topology and active packets, then
hold the same layout with unrelated nodes dimmed, then hide unrelated nodes
and fit the path. The holds are 5, 5, and 8 seconds within 30-second workloads.
Named screenshots preserve every stage. The blocked path includes the intended
Storage 1 destination; only observed traffic is animated. The negative scene
requires VNI 8 TCP requests received by ToR 2 on the inter-switch link. Untagged
host and internal DPU observations remain visible through connection correlation.
The positive scene requires VNI 3 storage response packets.

## Relationship to the coworker's scripts

The source checkout is `/home/jshrake/code/vmctl-nico-netris`. Its numbered scripts
prepare the lab separately on the VM host; they cannot run in a guest terminal.

| Source scripts | Scenario evidence |
| --- | --- |
| `00_*`, `01_register_storage.py`, `02_prepare_storage.py` | Prepared services and storage; only the export configuration is shown |
| `02_boot_fabric.py`, `02_evpn_gateway.py`, `02_admin_routes.py`, `02_netboot_hosts.py` | Applied fabric policy and ready compute |
| `02_tenant_plan.py`, `02_tenant_routes.py`, `03_tenant_allocations.py` | NICo/Netris VPC and instance configuration |
| `tests/controller-support/controller-api.py`, `run-demo.py` | Netris cookie authentication, NICo bearer authentication and API paths |
| `tests/tenant-nfs/isolation.py` | Positive → negative → positive test order |

The coworker's fresh allocation flow attaches Storage 1 only to VPC 1.
This prepared variant also attaches Storage 2 to VPC 2. Preparation moved
Storage 1 from cluster 2 to cluster 1 and Storage 2 from cluster 1 to cluster 2
through the Netris API, regenerating their managed ARM switch attachments from
the returned VNet and physical port inventory.
The existing NICo VPCs, prefixes, and instances already had matching VNIs and
were verified and reused. The recording reapplies both host interface bindings and the first cluster
membership through the supported controller APIs.
For another deployment, supply a verified `--networks` file; do not copy these
IDs, VNIs, or prefixes into a fresh deployment.

## Controller API calls

Each command runs in its controller VM:

| Controller | Endpoint | Visible JSON |
| --- | --- | --- |
| NICo | `/v2/org/ncx/nico/vpc?pageSize=100` | IDs, names, VNIs, readiness |
| NICo | `PATCH /v2/org/ncx/nico/instance/{host1Id}` | Host 1 prefix request, VPC assignment, interface address and readiness |
| NICo | `PATCH /v2/org/ncx/nico/instance/{host2Id}` | Host 2 prefix request, VPC assignment, interface address and readiness |
| Netris | `/api/v2/vpc` | `isSuccess`, VPC IDs, names, VNIs |
| Netris | `PUT /api/v2/server-cluster/{cluster1Id}` | Complete member list, success response and verified Storage 1 readback |

The controller guests need `bash`, `curl` and `jq`. Install missing tools during
lab preparation; the scenario checks availability and never installs packages.
Authentication follows the coworker's helpers: NICo uses the installed
Keycloak service account; Netris uses its bootstrap hostname/password and
session cookies. Netris TLS verification is disabled only for its self-signed
loopback ingress, as in that helper.

`api.py` obtains authentication privately, creates a temporary curl config with
the bearer or session-cookie header, then invokes Bash to execute the displayed
pipeline. The auth file is inside a private directory, mode 0600, and removed
after success or failure. The Netris cookie header uses the helper's loopback
cookie scope while preserving the ingress Host header.
The command contains only `"$CURL_AUTH"`, never a token or password. Do not use
`set -x` for these commands. The generated `scripts/nico-*.sh` files preserve the displayed host writes and
inventory queries. The Netris write is built from the freshly verified member
list and tags. `configure.py` saves its exact shell command, request, previous
network state, dispatch marker, response, and readback in a private
`/var/tmp/vmctl-viz-configure-*` directory inside the relevant controller.
Credentials use a separate temporary directory and are never journaled.

Writes are never automatically retried. If a request fails ambiguously, inspect
its journal and read the controller before another run. The preflight refuses
extra host interfaces, secondary VPCs, custom interface routing, unexpected
addresses, wrong machine identity, changed storage members, or unowned clusters.
Each host PATCH replaces only the verified interface list; it does not request
a reboot or change boot settings. To recover a changed interface, translate the
saved `before.json` interface into the deployed `InterfaceCreateRequest` schema
and PATCH that binding; do not replay a full instance response as a request.
The Netris membership request already contains the saved prior membership.
These idempotent requests require no rollback when readback matches.
All command responses come from live curl/jq; Python verifies the actual response
and a separate controller read before accepting the update. Final readiness
is checked separately; a Configuring response is never labeled complete.

## Build and run

Build locally with Python 3 (standard library only), using a current local copy
of the manifest registered on the backend:

```sh
python3 examples/scenarios/netris-spark5/build.py \
  --source /path/to/local/vm.yaml
```

The builder writes readable YAML and bundled guest scripts under the ignored
`output/` directory. Edit [scenario.yaml.in](scenario.yaml.in) to preserve scene
changes across builds, or edit the generated YAML for one run.
`--networks` uses the JSON format in the local mapping. The demo assumes each
compute host has the first usable address in its assigned prefix; the traffic
script verifies that address and the DPU gateway before each workload.
The route-target ASN defaults to the coworker's `4266030000`; it is checked in
the live switch configuration.

Use the existing launcher:

```sh
python3 examples/scenarios/netris/run.py \
  examples/scenarios/netris-spark5/output/check.yaml \
  --bin target/release/vmctl-viz
```

Connection tokens are off by default. Add `--token-file /path/to/backend.token`
when the backend requires a token.

Then use `scenario.yaml` to record, or `live.yaml --interactive` to present.
The launcher defaults to the retained Spark5 backend and registered manifest;
use `--backend` and `--backend-source` for another deployment.
Headless runs need Xvfb; use `--xvfb /path/to/Xvfb` when it is not on PATH.
Recording additionally needs FFmpeg with libx264. Configuration checks and
terminal preparation finish before recording starts. The controller applies
interface updates asynchronously and suppresses inventory processing during its
stale-inventory threshold. The scenario waits up to ten minutes for both hosts
to become Ready. An edited export may trim this idle wait; retain the full
capture and exact trim times with the run report. The active scenes take roughly
four minutes, depending on API and storage response times.

`check.yaml` runs the same operations and assertions without video or
presentation holds. `live.yaml` starts paused in a resizable 1500×960 window with
recording disabled. It can be maximized using the desktop window controls.
Next and Continue use the normal scenario controls. Add `break: true` after a
configuration screenshot or test result for presenter checkpoints.

Every run retains terminal transcripts, configuration scripts, named traffic
snapshots, screenshots and `result.json`; recordings also retain `video.mp4`.
The initial read uses three direct-I/O readers for 30 seconds. The negative
test uses bounded concurrent connection attempts for 30 seconds plus a mount
probe. The bounded test mount uses `softerr` so an RPC timeout remains
`ETIMEDOUT`; generic I/O and permission failures still fail the isolation test.
The final read uses a new 16 MiB file and a three-second read window in Terminal.
Each traffic assertion uses its own named pre-workload snapshot; historic
packets cannot satisfy a later test. The Storage 1 NFS export is checked before
recording so client filtering cannot explain cross-VPC denial.

## Local checks

```sh
python3 -m unittest discover -s examples/scenarios/netris-spark5 -p 'test_*.py'
python3 -m unittest discover -s examples/scenarios/netris -p 'test_*.py'
```

These check configuration drift, unexpected storage membership, cross-VPC route
targets, NFS permission masking, and the reused workload lifecycle. API tests
run real curl/jq pipelines against a local HTTP fixture, including authentication,
HTTP failures, response drift, actual PATCH payloads, guarded replacement,
write journaling, readback drift, and credential cleanup. They need Bash, curl and
jq on the test host. They do not provision or change the lab. Use `check.yaml`
for live rehearsal.

## Recorded demo · 2026-10-22

The [4:10 recording](output/recordings/1792700386964728-581940/presentation-hero.mp4)
opens with a three-second view of the full topology, introduces the simulated
fabric in vmctl, configures the two host interfaces
through NICo and Storage 1 through Netris, then tests storage access from both
hosts. Four slides and nineteen captions explain the controller roles, VPCs,
VNIs, route separation, and the graph controls. Terminal summaries distinguish
TCP probes from NFS reads and mount attempts.

All 169 scenario steps passed. Host 1 read 6 GiB from Storage 1. Host 2 made
3,840 blocked connection attempts and could not mount Storage 1; the traffic
assertion captured 131 requests received by ToR 2 in VNI 8. Host 1 then mounted
the share again and read a new file. The full → highlighted → path-only sequences
took 21.5 and 21.4 seconds within their active 30-second workloads.

The [presentation report](output/recordings/1792700386964728-581940/presentation-result.json)
records the 2560×1440, 30 FPS H.264 output. The full video decoded without errors,
and 21 frames from the final MP4 were reviewed for text, timing and traffic.
The 21 scenario/API tests and eight workload tests passed.

The recorder completed its caption export successfully. Only the idle readiness
interval from 113.316 to 383.333 seconds was removed. The full capture remains
in `video.mp4`; the [edit metadata](output/recordings/1792700386964728-581940/presentation-edit.json)
contains the exact times and FFmpeg command. This revision's scripts, test logs,
review frames and controller journals are under `artifacts/netris-spark5-copy/`.
The recorded journals are in `controller-journals/1792700386/`.

The opening uses the existing `screenshots/00-topology-ready.png` frame. FFmpeg
prepended the still to `presentation.mp4` without re-encoding the existing video.
The [opening edit metadata](output/recordings/1792700386964728-581940/presentation-hero-edit.json)
records the command and verification. No new recording was made.

The lab keeps Storage 2 in VPC 2 to advertise the storage subnet there, allowing
Host 2's requests to reach ToR 2 while Storage 1 remains isolated in VPC 1.
The capture backend also observes internal native-device peer interfaces when
the device has an external TAP. A separate unroutable probe checked Host 2 →
DPU 2 ingress; offloaded forwarding is observed at the external TAPs. Lab and
capture changes are documented under `artifacts/netris-spark5-path-fix/`.
Artifacts and videos are ignored by Git.

## Manual commands in the web viewer

The Spark5 host bundle is `/home/dt-admin/netris-demo`. `vm/` contains standalone
scripts whose filenames include their target VM; `spark5/` contains launchers
that pass the matching script through `vm shell`.

The six target VMs also have their own commands installed under
`/home/vm/netris-demo/bin`: `nico-netris-demo-host-1`, `nico-netris-demo-host-2`,
`nico-netris-demo-nico`, `nico-netris-demo-netris`, `nico-netris-demo-storage`,
and `nico-netris-demo-tor2`. In an existing viewer terminal, run:

```bash
source ~/netris-demo/env.sh
demo-help
```

New interactive Bash terminals load the environment automatically. The VM user's
Bash history includes setup, help, and that VM's commands. `demo-help` lists the
commands in order, including the PATCH/PUT commands that reapply the verified
controller bindings. The installer does not execute controller configuration.

Start Network capture, then run `host1-storage1-read` on Host 1. It mounts Storage
1 if needed and reads the existing qualification file in 128 MiB direct-I/O
chunks for 30 seconds with three readers. Repeat as needed; use
`host1-storage1-unmount` when finished. On Host 2, run `host2-storage1-probe`, then
`host2-storage1-mount-test`. These expect blocked access to the same Storage 1.
Existing mounts and files are preserved.

Rebuild and install from a verified mapping:

```bash
python3 examples/scenarios/netris-spark5/build_manual.py --output /tmp/netris-demo
# Copy the bundle to /home/dt-admin/netris-demo on Spark5, then on Spark5:
python3 /home/dt-admin/netris-demo/install-vms.py /home/dt-admin/netris-demo
```

`install-vms.py` preserves prior Bash configuration and history, adds environment
hooks to `.bashrc` and the active login profile, and backs up changed installed
files before replacement. Sourcing the environment puts the demo commands first
on `PATH` and clears Bash's cached command paths, including in existing terminals.
