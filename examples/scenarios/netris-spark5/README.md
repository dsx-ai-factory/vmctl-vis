# Spark5: NICo + Netris configuration and testing

Show the prepared lab's configuration, then prove the resulting access policy.
This scenario uses the existing app unchanged. Controller and switch operations
are read-only; the three bounded NFS tests own their temporary files and mounts.
No initial setup, allocation, storage reassignment, or teardown runs on camera
or during scenario preparation.

## Story

| Scene | Evidence |
| --- | --- |
| Two VPCs, one fabric | Full topology, compute hosts and their VNIs |
| NICo API | Visible `curl | jq` requests for VPCs, instances and tenant prefixes |
| Netris API | Visible `curl | jq` requests for VPCs and Server Cluster storage membership |
| Applied fabric policy | ToR 2's actual VRF VNIs and separate import/export route targets |
| Storage export | Storage address, MTU and an export that permits both client addresses |
| Same-VPC reads | Host 1 reads a fresh file; observed storage response packets |
| Cross-VPC attempts | Host 2 reaches its gateway but cannot connect to TCP 2049 or mount NFS |
| Storage recheck | Host 1 mounts again and reads another fresh file after the negative test |

The API scenes maximize Terminal and show the actual shell command before its
live, formatted JSON response. `bash -v` prints the exact source it executes;
it does not expand credentials into the command display. `curl` performs the
request and `jq` selects the two demo resources and the fields shown. Each
response is validated before its PASS marker. HTTP failures, jq failures,
missing resources, changed VNIs or memberships stop the scenario.
The applied switch policy and NFS export retain their concise summaries.

The intended narration is: “NICo configures compute. Netris attaches storage.
They agree on the VNI. The switch keeps the route targets separate. Now watch
the access policy hold under real traffic.”

The retained Spark5 deployment has Host 1 and Storage 2 in VNI 3, and Host 2
and Storage 1 in VNI 8. The test destination is Storage 2 at `198.18.250.20`.
The default mapping comes from [the existing lab mapping](../netris/networks.json)
and is checked live before recording. These are two VPCs under one tenant
account; this demonstrates data-plane isolation, not customer API authorization.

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

The coworker's fresh allocation flow attaches Storage 1 only to VPC 1; the
retained Spark5 lab has a later storage swap and two attachments. This scenario
shows the retained state honestly. For a newly prepared lab, supply a verified
`--networks` file and `--storage-vm nico-netris-demo-storage --storage-label Storage`.
Omit `storageName` from the second mapping if its cluster is empty. Do not copy
old IDs, VNIs, or prefixes into a fresh deployment.

## Command-line proof points

Each command runs in its controller VM:

| Controller | Endpoint | Visible JSON |
| --- | --- | --- |
| NICo | `/v2/org/ncx/nico/vpc?pageSize=100` | IDs, names, VNIs, readiness |
| NICo | `/v2/org/ncx/nico/instance?pageSize=100` | IDs, names, VPC assignments, readiness |
| NICo | `/v2/org/ncx/nico/vpc-prefix?pageSize=100` | Names, VPC assignments, prefixes, readiness |
| Netris | `/api/v2/vpc` | `isSuccess`, VPC IDs, names, VNIs |
| Netris | `/api/v2/server-cluster` | `isSuccess`, cluster IDs, VPC assignments, state, storage members |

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
`set -x` for these commands. The generated `scripts/nico-*.sh` and
`scripts/netris-*.sh` files preserve the exact displayed queries for review.
All returned JSON is produced by the live curl/jq pipeline; Python checks that
same JSON before reporting success.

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
`--networks` uses the JSON format in the linked mapping. The demo assumes each
compute host has the first usable address in its assigned prefix; the traffic
script verifies that address and the DPU gateway before each workload.
The route-target ASN defaults to the coworker's `4266030000`; it is checked in
the live switch configuration.

Use the existing launcher with the backend connection token:

```sh
python3 examples/scenarios/netris/run.py \
  examples/scenarios/netris-spark5/output/check.yaml \
  --bin target/release/vmctl-viz \
  --token-file /path/to/backend.token
```

Then use `scenario.yaml` to record, or `live.yaml --interactive` to present.
The launcher defaults to the retained Spark5 backend and registered manifest;
use `--backend` and `--backend-source` for another deployment.
Headless runs need Xvfb; use `--xvfb /path/to/Xvfb` when it is not on PATH.
Recording additionally needs FFmpeg with libx264. Configuration checks and
terminal preparation finish before recording starts. Allow roughly three
minutes on camera, depending on API and storage response times.

`check.yaml` runs the same real operations and assertions without video or
presentation holds. `live.yaml` starts paused; Next and Continue use the normal
scenario controls. Add `break: true` after a configuration screenshot or test
result for presenter checkpoints.

Every run retains terminal transcripts, configuration scripts, named traffic
snapshots, screenshots and `result.json`; recordings also retain `video.mp4`.
The initial read uses three direct-I/O readers for 20 seconds. The negative
test uses bounded concurrent connection attempts for 20 seconds plus a mount
probe. The final read uses a new 16 MiB file and a three-second read window.
Each traffic assertion uses its own named pre-workload snapshot; historic
packets cannot satisfy a later test. NFS export permissions are checked before
recording so client filtering cannot explain cross-VPC denial.

## Local checks

```sh
python3 -m unittest discover -s examples/scenarios/netris-spark5 -p 'test_*.py'
python3 -m unittest discover -s examples/scenarios/netris -p 'test_*.py'
```

These check configuration drift, unexpected storage membership, cross-VPC route
targets, NFS permission masking, and the reused workload lifecycle. API tests
run real curl/jq pipelines against a local HTTP fixture, including authentication,
HTTP failures, response drift and credential cleanup. They need Bash, curl and
jq on the test host. They do not provision or change the lab. Use `check.yaml`
for live rehearsal.

## Verified recording · 2026-10-20

The live rehearsal and all 147 steps of the recorded run passed. All five
displayed curl/jq queries returned the expected live resources. The recorded run
read 3 GiB from Storage 2, rejected all 2,560 cross-VPC connection attempts and the NFS mount,
then passed a fresh Host 1 read. Each workload reported its I/O stopped and its
temporary mount removed. The applied route-target policy matched the controller
VNIs; the export permitted both test clients.

The [3:13 recording](output/recordings/1792524124601463-702401/video.mp4) is
2560×1440 at 30 FPS. Its [run report](output/recordings/1792524124601463-702401/result.json)
records 58.0 FPS acquisition and no dropped queue frames. The full terminal
screens retain both the shell command and JSON, including the longer
[Server Cluster response](output/recordings/1792524124601463-702401/screenshots/02b-netris-cluster-api.png).
FFmpeg decoded the complete export successfully. These local artifacts are
ignored by Git.

Separate lab preparation installed Ubuntu's jq package and its two dependencies
on the Netris controller. Package staging was removed after installation; no
package installation appears in the scenario or recording. The local suite
passed 13 configuration/API tests and seven shared workload tests.
