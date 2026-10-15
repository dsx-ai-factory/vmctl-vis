# Local launcher toy

Two Ubuntu VMs (one CPU and 1 GiB RAM each), one shared L2 network, and a
1 GiB persistent data volume attached to the first VM. The volume is an
unformatted block device; this example does not format or mount it. No DHCP,
NAT, or application server is installed. Guest access and readiness use vsock SSH.

This example uses the current local `library/ubuntu-26.04-amd64` image tag.
Use a vmctl state directory containing that image, and check `vm doctor` first.
It explicitly requests KVM.

From the vmctl-viz checkout, start the stack **before** the UI:

```sh
toy_state=/path/to/your/vmctl/state
vm --state-dir "$toy_state" stack up -f examples/launcher-toy/vm.yaml
cargo run -- --vm-state-dir "$toy_state" examples/launcher-toy/vm.yaml
```

The launcher discovers the existing stack without running Up again. Opening
its manifest selects the same named deployment. It should show two running
VMs, a present network, and a ready volume. The cached image has a readiness
probe but no health probe, so health is unknown even after readiness passes.

To connect the browser instead:

```sh
just web-build
just backend --dist dist --vm-state-dir "$toy_state"
```

Open the printed Launcher URL. No `--stack` argument is needed to discover the
CLI-created deployment. To use the same backend from desktop, pass its URL and
printed token with `--backend` and `--backend-token`.

To inspect the guests:

```sh
vm --state-dir "$toy_state" stack ps -f examples/launcher-toy/vm.yaml
vm --state-dir "$toy_state" shell launcher-toy-web -- uname -sr
vm --state-dir "$toy_state" shell launcher-toy-worker -- uname -sr
```

**Stop** preserves all disks and networks; **Restart** runs Stop then Up.
**Down** removes VM disks and the owned network but retains the named volume.
To remove all resources created by this toy when finished:

```sh
vm --state-dir "$toy_state" stack down launcher-toy --force --volumes
```

This does not remove the cached Ubuntu image. Close the desktop window and
stop any separately started backend when you no longer need them.
