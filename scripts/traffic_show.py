#!/usr/bin/env python3
# /// script
# requires-python = ">=3.10"
# dependencies = ["PyYAML>=6,<7"]
# ///
"""Generate real UDP, HTTP, and VXLAN traffic across a running vmctl stack.

Open the UI's Network tab and Start capture before running this script.
Linux guests need Python 3, iproute2, and passwordless sudo. No guest installs.
Temporary addresses/tunnels are removed on completion, Ctrl+C, or disconnect.
"""
import argparse
import base64
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
import ipaddress
import json
from pathlib import Path
import queue
import signal
import subprocess
import sys
import threading
import time
import uuid

PHASES = ("Shared-network fan-out", "Hub sweep", "Network chase",
          "Storage bursts", "VXLAN rainbow", "All-links finale")
UDP_PORT, HTTP_PORT = 49000, 49080
RESERVED = ipaddress.ip_network("198.18.0.0/15")


def plan(machines, manifest, vxlan=True):
    """Use observed NIC MACs and shared networks, never guessed guest names."""
    stack = manifest["name"]
    declared = manifest.get("vms")
    if not isinstance(declared, dict) or not declared:
        raise ValueError("The YAML must declare at least two VMs under 'vms'")
    inventory = {m["name"]: m for m in machines}
    missing = sorted(set(declared) - inventory.keys())
    if missing:
        raise ValueError("VMs missing from this catalog; check --state-dir: " + ", ".join(missing))
    nodes = [inventory[name] for name in sorted(declared)]
    if any(m.get("stack") != stack for m in nodes):
        raise ValueError(f"Declared VM names must belong to stack {stack!r} in the selected catalog")
    stopped = [m["name"] for m in nodes if m["state"] != "running"]
    if stopped:
        raise ValueError("Start the whole stack first: " + ", ".join(stopped))
    networks = defaultdict(list)
    for node in nodes:
        seen = set()
        for nic in node["nics"]:
            # One interface per VM per L2 segment avoids ambiguous connected routes.
            if nic["network_name"] in seen:
                continue
            seen.add(nic["network_name"])
            networks[nic["network_name"]].append((node["name"], nic["mac"]))
    networks = {net: members for net, members in networks.items() if len(members) >= 2}
    if len(networks) > 200 or any(len(members) > 200 for members in networks.values()):
        raise ValueError("This demo supports at most 200 networks and 200 endpoints per network")
    result = {m["name"]: [] for m in nodes}
    degree = {m["name"]: sum(any(n == m["name"] for n, _ in members)
                              for members in networks.values()) for m in nodes}
    hubs = sorted(degree, key=lambda n: (-degree[n], n))[:4]
    storage = {m["name"] for m in nodes if m.get("volumes")}
    # Prefer disjoint, low-degree pairs: edge/tenant links in a fabric, but no
    # dependency on role names, rack counts, NIC ordering, or a particular YAML.
    overlays, used = {}, set()
    candidates = sorted(networks, key=lambda net: (len(networks[net]),
                        sum(degree[n] for n, _ in networks[net]), net))
    if vxlan:
        for net in candidates:
            pair = [n for n, _ in networks[net] if n not in used][:2]
            if len(pair) == 2:
                overlays[net] = pair
                used.update(pair)
            if len(overlays) == 4:
                break
    overlay_ids = {net: i for i, net in enumerate(overlays, 1)}
    largest = max((len(m) for m in networks.values()), default=0)
    for number, (network, members) in enumerate(sorted(networks.items()), 1):
        ips = {name: f"198.18.{number}.{i + 10}" for i, (name, _) in enumerate(members)}
        names = [n for n, _ in members]
        hub = min(names, key=lambda n: (-degree[n], n))
        for i, (name, mac) in enumerate(members):
            peers = [ips[n] for n, _ in members if n != name]
            link = dict(network=network, mac=mac, ip=ips[name],
                        peer=ips[names[(i + 1) % len(members)]], peers=peers,
                        fanout=len(members) == largest, hub=name == hub,
                        sweep=[hubs.index(n) for n in names if n in hubs],
                        wave=(number - 1) % 4, storage=not storage or bool(storage.intersection(names)),
                        rainbow=not vxlan)
            if name in overlays.get(network, []):
                pair, ident = overlays[network], overlay_ids[network]
                side = pair.index(name)
                link["overlay"] = dict(vni=5000 + ident, ip=f"198.19.{ident}.{side + 1}",
                                       peer=f"198.19.{ident}.{2 - side}", remote=ips[pair[1 - side]])
                link["rainbow"] = True
            result[name].append(link)
    if any(not links for links in result.values()):
        raise ValueError("Every VM must have at least one network shared with another stack VM")
    return result


def active(link, phase, elapsed, phase_seconds):
    """Select physical links so bursts move through the existing topology."""
    if phase == 0:
        return link["fanout"]
    if phase == 1:
        return int((elapsed % phase_seconds) * 4 / phase_seconds) in link["sweep"]
    if phase == 2:
        return link["wave"] == int((elapsed % phase_seconds) * 4 / phase_seconds)
    if phase == 3:
        return link["storage"]
    if phase == 4:
        return link["rainbow"]
    return True


def emit(kind, **values):
    print("FABRIC " + json.dumps(dict(kind=kind, **values)), flush=True)


def guest(config):
    # All of these operations occur inside a VM through `vm shell`.
    import fcntl
    import http.server
    import os
    import socket

    stop = threading.Event()
    for sig in (signal.SIGINT, signal.SIGTERM):
        signal.signal(sig, lambda *_: stop.set())
    stats = dict(udp_sent=0, udp_received=0, http_ok=0, errors=0)
    error_samples = []
    undo, sockets, servers = [], [], []
    commands = queue.Queue()

    def failed(operation, error):
        stats["errors"] += 1
        if len(error_samples) < 3:
            error_samples.append(f"{operation}: {error}")

    def control():
        try:
            # Raw reads avoid leaving a daemon thread holding Python's buffered
            # stdin lock when a guest finishes before the host closes its pipe.
            buffer = b""
            while b"\n" not in buffer:
                chunk = os.read(sys.stdin.fileno(), 4096)
                if not chunk:
                    return
                buffer += chunk
            line, _, pending = buffer.partition(b"\n")
            command = json.loads(line)
            commands.put(command)
            if not command.get("stop") and not pending:
                os.read(sys.stdin.fileno(), 1)  # Stop command or lost host connection.
        except (OSError, ValueError) as error:
            emit("error", message=f"Host control channel: {error}")
        finally:
            stop.set()

    threading.Thread(target=control, daemon=True).start()

    def ip(*args):
        return subprocess.check_output(["ip", *args], text=True, stderr=subprocess.STDOUT)

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            body = (config["name"] + "\n").encode().ljust(16384, b".")
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            try:
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError):
                pass  # A client that has stopped no longer needs the response.

        def log_message(self, *_):
            pass

    try:
        # A kernel lock also prevents overlapping runs from sharing addresses.
        with open("/run/vmctl-traffic-show.lock", "a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            try:
                current = json.loads(ip("-j", "address", "show"))
                for interface in current:
                    for address in interface.get("addr_info", []):
                        if ipaddress.ip_address(address["local"]) in RESERVED:
                            raise RuntimeError("198.18.0.0/15 is already in use; refusing to replace guest addresses")
                for route in json.loads(ip("-j", "-4", "route", "show", "table", "all")):
                    dest = route.get("dst", "default")
                    if dest != "default" and ipaddress.ip_network(dest, strict=False).overlaps(RESERVED):
                        raise RuntimeError("198.18.0.0/15 overlaps an existing guest route")
                interfaces = {i["address"].lower(): i for i in current if "address" in i}
                for link in config["links"]:
                    interface = interfaces[link["mac"].lower()]
                    dev = interface["ifname"]
                    if "UP" not in interface["flags"]:
                        ip("link", "set", dev, "up")
                        undo.append(("link", "set", dev, "down"))
                    ip("address", "add", link["ip"] + "/24", "dev", dev)
                    undo.append(("address", "del", link["ip"] + "/24", "dev", dev))
                    if overlay := link.get("overlay"):
                        tunnel = "vs" + config["run"][:6] + str(overlay["vni"])
                        ip("link", "add", tunnel, "type", "vxlan", "id", str(overlay["vni"]),
                           "local", link["ip"], "remote", overlay["remote"], "dev", dev,
                           "dstport", "4789", "nolearning")
                        undo.append(("link", "del", tunnel))
                        ip("address", "add", overlay["ip"] + "/30", "dev", tunnel)
                        ip("link", "set", tunnel, "up")
                    sender = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
                    sockets.append(sender)
                    sender.bind((link["ip"], 0))
                    link["sender"] = sender
                    if overlay := link.get("overlay"):
                        sender = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
                        sockets.append(sender)
                        sender.bind((overlay["ip"], 0))
                        overlay["sender"] = sender

                receiver = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
                sockets.append(receiver)
                receiver.bind(("0.0.0.0", UDP_PORT))
                receiver.settimeout(0.2)

                def receive():
                    while not stop.is_set():
                        try:
                            receiver.recvfrom(2048)
                            stats["udp_received"] += 1
                        except socket.timeout:
                            continue
                        except OSError:
                            if not stop.is_set():
                                stats["errors"] += 1
                            return

                threading.Thread(target=receive, daemon=True).start()
                server = http.server.ThreadingHTTPServer(("0.0.0.0", HTTP_PORT), Handler)
                servers.append(server)
                server.daemon_threads = True
                threading.Thread(target=server.serve_forever, daemon=True).start()
                emit("ready")
                waiting = time.monotonic()
                while not stop.is_set():
                    try:
                        command = commands.get(timeout=0.2)
                        break
                    except queue.Empty:
                        if time.monotonic() - waiting > 65:
                            raise TimeoutError("Host did not start the show within 65 seconds")
                else:
                    command = {"stop": True}
                if command.get("stop"):
                    stop.set()
                stop.wait(max(0, command.get("start", 0) - time.time()))
                epoch = time.monotonic()
                last_http = -1
                while not stop.is_set() and (elapsed := time.monotonic() - epoch) < config["duration"]:
                    tick_start = time.monotonic()
                    phase = int(elapsed / config["phase_seconds"]) % len(PHASES)
                    candidates = []
                    for link in config["links"]:
                        if not active(link, phase, elapsed, config["phase_seconds"]):
                            continue
                        endpoint = link.get("overlay", link) if phase == 4 else link
                        peers = [endpoint["peer"]]
                        if phase == 0 and link["hub"]:
                            peers = link["peers"]
                        for peer in peers:
                            try:
                                payload = (f"fabric phase={phase} from={config['name']}\n").encode()
                                endpoint["sender"].sendto(payload.ljust(1200, b"*"),
                                                          (peer, UDP_PORT))
                                stats["udp_sent"] += 1
                            except OSError as error:
                                failed(f"UDP phase {phase} to {peer}", error)
                        candidates.append(endpoint)
                    if candidates and int(elapsed) != last_http:
                        last_http = int(elapsed)
                        endpoint = candidates[last_http % len(candidates)]
                        try:
                            with socket.create_connection((endpoint["peer"], HTTP_PORT), timeout=0.8,
                                                          source_address=(endpoint["ip"], 0)) as client:
                                client.sendall(b"GET / HTTP/1.0\r\nHost: fabric-show\r\n\r\n")
                                while client.recv(32768):
                                    pass
                                stats["http_ok"] += 1
                        except OSError as error:
                            failed(f"HTTP phase {phase} to {endpoint['peer']}", error)
                    stop.wait(max(0, tick_start + 1 / config["pps"] - time.monotonic()))
            finally:
                stop.set()
                for server in servers:
                    server.shutdown()
                    server.server_close()
                for sock in sockets:
                    sock.close()
                failures = []
                for command in reversed(undo):
                    try:
                        ip(*command)
                    except subprocess.CalledProcessError as error:
                        failures.append(error.output.strip())
                if failures:
                    raise RuntimeError("Guest cleanup failed: " + "; ".join(failures))
    except Exception as error:
        emit("error", message=str(error))
        return 1
    emit("done", **stats, error_samples=error_samples)
    return 0


def resolve_inventory(vm_bin, state_dir, stack):
    """Honor vmctl's selected catalog, then discover a unique registered match."""
    def read(cli, args):
        try:
            return subprocess.check_output(cli + args, text=True, timeout=30,
                                           stderr=subprocess.STDOUT)
        except (OSError, subprocess.SubprocessError) as error:
            detail = getattr(error, "output", None) or str(error)
            raise RuntimeError(f"Cannot inspect vmctl catalog with {cli + args!r}: {detail}\n"
                               "Use --state-dir to select the stack's catalog explicitly.") from error

    def inventory(cli):
        return json.loads(read(cli, ["ps", "--format", "json"]))["machines"]

    def owns_stack(machines):
        return any(machine.get("stack") == stack for machine in machines)

    cli = [vm_bin] + (["--state-dir", str(state_dir)] if state_dir is not None else [])
    machines = inventory(cli)
    if state_dir is not None or owns_stack(machines):
        return cli, machines

    # This CLI currently exposes the registry as a fixed-column table only.
    # Read PATH by its header position, preserving spaces inside directory names.
    lines = read([vm_bin], ["state", "list"]).splitlines()
    if not lines or lines[0].split() != ["ID", "NAME", "DEFAULT", "PATH"]:
        raise RuntimeError("Cannot read 'vm state list'; use --state-dir explicitly.")
    start = lines[0].index("PATH")
    directories = list(dict.fromkeys(line[start:].strip() for line in lines[1:] if line.strip()))
    if any(not Path(directory).is_absolute() for directory in directories):
        raise RuntimeError("Invalid path in 'vm state list'; use --state-dir explicitly.")

    matches = []
    for directory in directories:
        candidate = [vm_bin, "--state-dir", directory]
        machines = inventory(candidate)
        if owns_stack(machines):
            matches.append((candidate, machines))
    if not matches:
        raise ValueError(f"Stack {stack!r} was not found in vmctl's registered catalogs. "
                         "Bring it Up first or use --state-dir to select its catalog.")
    if len(matches) > 1:
        paths = ", ".join(cli[-1] for cli, _ in matches)
        raise ValueError(f"Stack {stack!r} exists in multiple catalogs: {paths}. "
                         "Use --state-dir to select one.")
    return matches[0]


def host(args):
    try:
        import yaml  # Only the host needs PyYAML; guests use the standard library.
    except ImportError as error:
        raise RuntimeError("PyYAML is required: run with 'uv run scripts/traffic_show.py …'") from error
    try:
        manifest = yaml.safe_load(args.stack_file.read_text())
    except yaml.YAMLError as error:
        raise ValueError(f"Invalid stack YAML: {error}") from error
    if not isinstance(manifest, dict):
        raise ValueError("The stack YAML must be a mapping")
    manifest["name"] = manifest.get("name") or args.stack_file.absolute().parent.name
    cli, machines = resolve_inventory(args.vm_bin, args.state_dir, manifest["name"])
    if len(cli) > 1:
        print(f"Using vmctl state: {cli[-1]}", flush=True)
    plans = plan(machines, manifest, vxlan=not args.no_vxlan)
    print(f"{len(plans)} nodes · {len({l['network'] for links in plans.values() for l in links})} networks")
    if args.dry_run:
        for name, links in plans.items():
            print(name + ": " + ", ".join(l["network"] + (f" [VNI {l['overlay']['vni']}]"
                  if "overlay" in l else "") for l in links))
        return 0
    print("In the UI: open Network → Start capture. Ctrl+C stops and cleans up.", flush=True)
    events, processes = queue.Queue(), {}
    source = base64.b64encode(Path(__file__).read_bytes()).decode()
    code = f"import base64; exec(compile(base64.b64decode('{source}'), '<fabric-show>', 'exec'))"
    run = uuid.uuid4().hex

    def watch(name, process):
        for line in process.stdout:
            if line.startswith("FABRIC "):
                try:
                    events.put((name, json.loads(line[7:])))
                except ValueError:
                    events.put((name, dict(kind="error", message="Invalid guest response: " + line)))
            else:
                events.put((name, dict(kind="log", message=line.strip())))
        events.put((name, dict(kind="exit", code=process.wait())))

    def send(process, command):
        if process.poll() is None:
            try:
                process.stdin.write(json.dumps(command) + "\n")
                process.stdin.flush()
            except (BrokenPipeError, OSError):
                pass  # The reader reports the exited guest's result.

    try:
        for name, links in plans.items():
            config = dict(name=name, links=links, run=run, duration=args.duration,
                          phase_seconds=args.phase_seconds, pps=args.pps)
            encoded = base64.b64encode(json.dumps(config).encode()).decode()
            process = subprocess.Popen(cli + ["shell", name, "--", "sudo", "-n", "python3", "-u", "-c",
                                              code, "--guest", encoded], stdin=subprocess.PIPE,
                                       stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1,
                                       start_new_session=True)
            processes[name] = process
            threading.Thread(target=watch, args=(name, process), daemon=True).start()
        ready, done, deadline = set(), {}, time.monotonic() + 60
        start, previous = None, None
        while len(done) < len(plans):
            if time.monotonic() > deadline:
                raise TimeoutError("Timed out waiting for guests")
            try:
                name, event = events.get(timeout=0.2)
                kind = event["kind"]
                if kind == "ready":
                    ready.add(name)
                    print(f"\rPreparing guests: {len(ready)}/{len(plans)}", end="", flush=True)
                elif kind == "done":
                    done[name] = event
                elif kind == "error" or kind == "exit" and name not in done:
                    raise RuntimeError(f"{name}: {event}")
                elif kind == "log" and event["message"]:
                    print(f"\n{name}: {event['message']}", flush=True)
            except queue.Empty:
                pass
            if start is None and len(ready) == len(plans):
                start = time.time() + 2
                deadline = time.monotonic() + args.duration + 20
                for process in processes.values():
                    send(process, dict(start=start))
                print("\nAll guests ready. Let's light it up.", flush=True)
            if start and (elapsed := time.time() - start) >= 0:
                phase = int(elapsed / args.phase_seconds) % len(PHASES)
                if phase != previous and elapsed < args.duration:
                    label = "UDP pulse" if phase == 4 and args.no_vxlan else PHASES[phase]
                    print(f"  {elapsed:5.0f}s  {label}", flush=True)
                    previous = phase
        totals = {k: sum(d[k] for d in done.values()) for k in ("udp_sent", "udp_received", "http_ok", "errors")}
        for name, result in done.items():
            for error in result.get("error_samples", []):
                print(f"{name}: {error}", file=sys.stderr)
        print("Finished; temporary addresses and VXLAN links removed.")
        print(json.dumps(totals, indent=2))
        return 1 if totals["errors"] else 0
    except KeyboardInterrupt:
        print("\nStopping traffic and restoring guest interfaces…", flush=True)
        return 130
    finally:
        for process in processes.values():
            send(process, dict(stop=True))
            try:
                process.stdin.close()
            except OSError:
                pass

        def reap(item):
            name, process = item
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
                print(f"Warning: {name} did not confirm cleanup; its guest time limit still applies.", file=sys.stderr)
            if process.returncode:
                print(f"{name}: guest exited with status {process.returncode}; check its output.", file=sys.stderr)

        with ThreadPoolExecutor(max_workers=len(processes) or 1) as pool:
            list(pool.map(reap, processes.items()))
        while not events.empty():
            name, event = events.get_nowait()
            if event["kind"] == "error":
                print(f"{name}: {event['message']}", file=sys.stderr)


def main():
    if len(sys.argv) > 1 and sys.argv[1] == "--guest":
        return guest(json.loads(base64.b64decode(sys.argv[2])))
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stack_file", type=Path, help="YAML manifest of the running stack")
    parser.add_argument("--state-dir", type=Path, help="select a vmctl catalog explicitly (default: discover the stack)")
    parser.add_argument("--vm-bin", default="vm")
    parser.add_argument("--no-vxlan", action="store_true", help="use UDP pulses instead of VXLAN tunnels")
    parser.add_argument("--duration", type=int, default=180, help="seconds (default: 180, maximum: 3600)")
    parser.add_argument("--phase-seconds", type=int, default=8, help="seconds per visual phase (default: 8)")
    parser.add_argument("--pps", type=int, default=200, help="UDP packets/second per active peer (default: 200, maximum: 1000)")
    parser.add_argument("--dry-run", action="store_true", help="show selected nodes and links without changing guests")
    args = parser.parse_args()
    if not 1 <= args.duration <= 3600 or not 1 <= args.phase_seconds <= 60 or not 1 <= args.pps <= 1000:
        parser.error("duration must be 1–3600, phase-seconds 1–60, and pps 1–1000")
    try:
        return host(args)
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
        print(f"Traffic show: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
