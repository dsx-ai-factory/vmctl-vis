# Native x86 fabric lab

A runnable topology for exercising the editor, live state, terminals, and stack
lifecycle on an x86 Linux host. All 18 guests use the cached
`library/ubuntu-26.04-amd64` image, hardware virtualization (`kvm`), and ordinary
virtio NICs. Explicit `arch: x86_64` and `accelerator: kvm` prevent a fallback to
ARM or software CPU emulation.

| Resource | Layout |
| --- | --- |
| 18 VMs | 2 controllers, 2 spines, 4 leaves, 8 workers, 2 storage nodes |
| 27 networks | Management, services, spine peer, 8 leaf uplinks, 8 worker links, 4 storage links, 4 tenant segments |
| 6 volumes | Two 4 GiB storage disks and four 1 GiB controller/worker disks |
| 72 NIC attachments | Shared networks and point-to-point links across four racks |
| 30 dependencies | Controllers → spines → leaves → storage → workers |

The VM budget is **18 vCPUs and 18 GiB RAM**, plus host overhead. Persistent data
volumes total 12 GiB of logical capacity; guest root disks use the base image's
copy-on-write storage. VM and network names use an `x86-fabric-` prefix so this
lab can coexist with the other examples.

These are ordinary Ubuntu guests. Role names and `LAB_ROLE`/`LAB_RACK` environment
values describe the topology; the example does not install NICo, routing,
switching, storage-server, or controller software. Networks are isolated L2
segments. The traffic-show script below supplies temporary addresses for a demo.
Guest access and readiness use vsock SSH, so Up does not need DHCP. Data volumes
are attached as unformatted block devices.

## Open in the UI

Choose the vmctl state directory that contains `library/ubuntu-26.04-amd64`:

```sh
vm_state=/path/to/your/vmctl/state
vm doctor
vm --state-dir "$vm_state" image list
vm --state-dir "$vm_state" stack validate -f examples/x86-fabric/vm.yaml
just run examples/x86-fabric/vm.yaml --vm-state-dir "$vm_state"
```

Click **Up**. The embedded backend uses the selected image catalog and registers
this manifest. Existing deployments are discovered by name and path. **Stop**
preserves disks, networks, and volumes; **Restart** stops and starts the stack.
The initial launch waits for each guest's SSH readiness in dependency order.

For the browser UI:

```sh
just web examples/x86-fabric/vm.yaml --vm-state-dir "$vm_state"
```

Open the printed Launcher URL and choose **File → Open live stack → x86-fabric**.
Both interfaces support Up, Stop, Restart, Down, and per-VM terminals.

If the image is absent, build it once using a vmctl checkout before opening the UI:

```sh
vm --state-dir "$vm_state" image build -t library/ubuntu-26.04-amd64 \
  /path/to/vmctl/library/roots/ubuntu-26.04-amd64/build
```

## Light up the network view

With the stack running, open **Network → Start capture** in the UI. From the
repository root, start the generic traffic show against this manifest:

```sh
just traffic examples/x86-fabric/vm.yaml
```

The script discovers the stack's vmctl catalog automatically. If this stack name
exists in multiple catalogs, select one with `--state-dir "$vm_state"`.

The script discovers all 18 VMs and 27 shared networks, then cycles through
fan-out, hub sweeps, moving bursts, storage traffic, four VXLAN overlays, and an
all-links finale. **Coverage / VNIs** shows VNIs 5001–5004; filter by VNI to focus
on one overlay. For a quieter view, focus on one network in the topology.

The default run lasts three minutes and sends 200 UDP packets per second per
active peer, with 1,200-byte payloads. Use `--pps 500` for more activity or
`--pps 20` for a quieter show. Ctrl+C stops early and restores guest
interfaces. `--dry-run` only prints the discovered plan; `--duration 60` runs for
one minute. The script needs no guest installs on this example's Ubuntu image.
See [the generic script documentation](../../README.md#generate-a-traffic-show)
for requirements and options when pointing it at other stacks.

## Inspect and clean up

```sh
vm --state-dir "$vm_state" stack ps -f examples/x86-fabric/vm.yaml
vm --state-dir "$vm_state" shell x86-fabric-rack-1-worker-a -- uname -m
```

The architecture check should print `x86_64`. Each VM's environment is available
at `/etc/vm/environment` inside the guest and can be read with sudo.

UI **Down** removes this stack's VMs and networks and retains the named volumes.
To also delete this example's data volumes when finished:

```sh
vm --state-dir "$vm_state" stack down x86-fabric --force --volumes
```

This removes only the `x86-fabric` stack's resources and preserves the cached image.
