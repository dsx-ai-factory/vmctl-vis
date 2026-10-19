#!/usr/bin/env python3
"""Desktop scenarios with real PTYs, fixture traffic, video decoding, and failures.

Requires a desktop display, FFmpeg, and `cargo build --workspace`. No VMs change.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import struct
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, default=ROOT / "target/debug/vmctl-viz")
    parser.add_argument("--server", type=Path, default=ROOT / "target/debug/vmctl-viz-server")
    parser.add_argument("--out", type=Path, default=ROOT / "artifacts/scenario-check")
    args = parser.parse_args()
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="vmctl-scenario-") as temporary:
        fixture = Path(temporary)
        for source in ("fake_vm.py", "fake_tcpdump.py"):
            shutil.copy(ROOT / "crates/server/tests" / source, fixture / source)
            (fixture / source).chmod(0o755)
        wrapper = fixture / "vm"
        wrapper.write_text(
            "#!/usr/bin/env python3\nimport os, runpy, sys\nfrom pathlib import Path\n"
            "root = Path(__file__).parent\n"
            "if sys.argv[1:2] == ['shell']:\n"
            "    with (root / 'shell-pids').open('a') as f: f.write(str(os.getpid()) + '\\n')\n"
            "    os.environ['PS1'] = '$ '\n"
            "    os.execv('/bin/sh', ['sh', '-i'])\n"
            "runpy.run_path(str(root / 'fake_vm.py'), run_name='__main__')\n"
        )
        wrapper.chmod(0o755)
        source = fixture / "vm.yaml"
        source.write_text("version: '0.6'\nname: lab\nnetworks:\n  lan: {}\n  fabric: {}\nvms:\n  app:\n    image: fixture/app:latest\n    cpus: 2\n    memory_mib: 2048\n    nics:\n      - network: lan\n      - network: fabric\n  worker:\n    image: fixture/app:latest\n    nics:\n      - network: lan\n")
        original = source.read_bytes()
        (fixture / "manifest").write_text(str(source))
        (fixture / "state").write_text("running")
        (fixture / "worker-state").write_text("running")
        (fixture / "capture-metadata.json").write_text(json.dumps({
            name: {"nics": [{"network_name": network, "network_id": network, "mac": f"02:00:00:00:00:0{index}"} for network in ("lan", "fabric")],
                   "runtime": {"nics": [{"network_id": network, "namespace_pid": "backend"} for network in ("lan", "fabric")]}}
            for index, name in enumerate(("app", "worker"), 1)
        }))
        (fixture / "script.py").write_text("print('python-file-' + str(6 * 7))\n")
        environment = {**os.environ, "XDG_CONFIG_HOME": str(fixture / "settings")}
        backend_log = (args.out / "backend.log").open("w")
        server = subprocess.Popen([str(args.server), str(source), "--listen", "127.0.0.1:0", "--vm-bin", str(wrapper), "--capture-bin", str(fixture / "fake_tcpdump.py")],
                                  stdout=subprocess.PIPE, stderr=backend_log, text=True, env=environment)
        try:
            line = server.stdout.readline().strip()
            assert line.startswith("Launcher: "), line
            origin, token = line.removeprefix("Launcher: ").split("/#token=")

            def run(name, steps, *, success=True, video=True, stop=False, ffmpeg=None):
                config = {"version": 1, "name": name, "source": "vm.yaml",
                          "presentation": {"viewport": [1280, 800], "pacing": "demo" if video else "test"},
                          "recording": {"enabled": video, "output": str(args.out / name), "fps": 30},
                          "defaults": {"timeout": "15s"}, "steps": steps}
                path = fixture / f"{name}.yaml"
                path.write_text(json.dumps(config, indent=2))
                command = [str(args.bin), "--scenario", str(path), "--backend", origin, "--backend-token", token]
                if ffmpeg:
                    command.extend(["--scenario-ffmpeg", str(ffmpeg)])
                output = args.out / name
                previous = set(output.glob("*"))
                process = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=environment)
                try:
                    if stop:
                        deadline = time.monotonic() + 15
                        while time.monotonic() < deadline:
                            logs = [p / "events.jsonl" for p in set(output.glob("*")) - previous]
                            if any(p.exists() and '"step_started"' in p.read_text() for p in logs):
                                process.send_signal(signal.SIGTERM)
                                break
                            time.sleep(.1)
                        else:
                            raise AssertionError("scenario did not start before cancellation")
                    stdout, stderr = process.communicate(timeout=90)
                except BaseException:
                    process.kill()
                    process.wait()
                    raise
                (args.out / f"{name}.log").write_text(stdout + stderr)
                runs = set(output.glob("*")) - previous
                assert len(runs) == 1, (name, runs, stderr)
                result_dir = runs.pop()
                result = json.loads((result_dir / "result.json").read_text())
                assert (process.returncode == 0) == success, (name, process.returncode, result, stderr)
                assert result["status"] == ("passed" if success else "failed"), result
                assert result["name"] == name, result
                if stop:
                    assert "Stopped" in result["error"], result
                    assert len(result["steps"]) == 1 and result["steps"][0]["status"] == "failed", result
                if not ffmpeg or not video:
                    checkpoint = result_dir / "screenshots" / ("final.png" if success else "failure.png")
                    png = checkpoint.read_bytes()
                    assert png[:8] == b"\x89PNG\r\n\x1a\n" and struct.unpack(">II", png[16:24]) == (1280, 800), checkpoint
                if video and not ffmpeg:
                    info = json.loads(subprocess.check_output(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height,nb_frames:format=duration", "-of", "json", str(result_dir / "video.mp4")]))
                    assert info["streams"][0]["width"] == 1280 and info["streams"][0]["height"] == 800, info
                    assert int(info["streams"][0]["nb_frames"]) > 1, info
                    subprocess.run(["ffmpeg", "-v", "error", "-i", str(result_dir / "video.mp4"), "-f", "null", "-"], check=True, timeout=30)
                    assert abs(float(info["format"]["duration"]) - result["duration_seconds"]) < 1., (info, result)
                assert source.read_bytes() == original, "scenario overwrote the source manifest"
                print(f"{name}: {result['status']} → {result_dir}", flush=True)
                return result_dir, result

            open_shell = {"terminal.open": {"resource": {"kind": "vm", "name": "app"}, "as": "shell"}}
            directory, result = run("complete", [
                {"wait": {"resource": {"kind": "vm", "name": "app"}, "state": "running"}},
                {"view.focus": {"resource": {"kind": "vm", "name": "app"}}},
                {"property.set": {"resource": {"kind": "vm", "name": "app"}, "path": "/cpus", "value": 3}},
                {"property.expect": {"resource": {"kind": "vm", "name": "app"}, "path": "/cpus", "equals": 3}},
                {"screenshot": "property.png"},
                open_shell,
                {"terminal.run": {"terminal": "shell", "script": "set -eu\nprintf '%s\\n' 'quoted $value `literal` λ'\nprintf '%s\\n' 'multiline-ok'"}},
                {"terminal.expect": {"terminal": "shell", "contains": "multiline-ok"}},
                {"terminal.run": {"terminal": "shell", "file": "script.py", "interpreter": ["python3", "-c"]}},
                {"terminal.expect": {"terminal": "shell", "contains": "python-file-42"}},
                {"terminal.run": {"terminal": "shell", "command": "exit 7", "expect_exit": 7}},
                {"terminal.send": {"terminal": "shell", "text": "export DEMO_PERSIST=persistent\r"}},
                {"terminal.run": {"terminal": "shell", "command": "test \"$DEMO_PERSIST\" = persistent"}},
                {"terminal.run": {"terminal": "shell", "command": "printf 'READ_READY\\n'; read answer; test \"$answer\" = yes", "wait": False}},
                {"terminal.expect": {"terminal": "shell", "contains": "READ_READY"}},
                {"terminal.send": {"terminal": "shell", "text": "yes\r"}},
                {"terminal.wait": "shell"},
                {"network.capture.start": {"as": "traffic"}},
                {"view.fit": {}},
                {"terminal.run": {"terminal": "shell", "script": "for n in 1 2 3 4 5; do printf 'traffic %s\\n' \"$n\"; sleep .4; done\nprintf 'traffic-complete\\n'", "wait": False}},
                {"network.show": {"capture": "traffic", "filter": {"network": "lan"}}},
                {"network.expect": {"capture": "traffic", "destination_ip": "10.0.0.2", "destination_port": 80, "min_packets": 1}},
                {"terminal.wait": "shell"},
                {"hold": "1s"},
                {"screenshot": "traffic.png"},
                {"network.capture.stop": "traffic"},
                {"panel.open": "terminal"},
                {"screenshot": "terminal.png"},
            ])
            assert len(result["steps"]) == 28, result
            assert (directory / "scripts/step-9.txt").read_text().startswith("print("), "script file was not retained"
            _, result = run("command-failure", [open_shell, {"terminal.run": {"terminal": "shell", "command": "exit 9"}}], success=False)
            assert "expected exit 0, got 9" in result["error"], result
            _, result = run("command-timeout", [open_shell, {"timeout": "300ms", "terminal.run": {"terminal": "shell", "command": "sleep 30"}}], success=False, video=False)
            assert "Timed out" in result["error"], result
            run("without-ffmpeg", [{"view.fit": {}}], video=False, ffmpeg=fixture / "missing-ffmpeg")
            run("cancelled", [{"hold": "30s"}], success=False, stop=True)
            bad_encoder = fixture / "bad-ffmpeg"
            bad_encoder.write_text("#!/bin/sh\n[ \"$1\" = -version ] && exit 0\nexit 1\n")
            bad_encoder.chmod(0o755)
            run("encoder-failure", [{"hold": "1s"}], success=False, ffmpeg=bad_encoder)
            # An external backend survives the app, so release must not depend on
            # embedded-server shutdown to reap PTYs and capture workers.
            pids = [int(p) for p in (fixture / "shell-pids").read_text().splitlines()]
            pids.extend(int(p.read_text()) for p in fixture.glob("br-*.pid"))
            deadline = time.monotonic() + 5
            while time.monotonic() < deadline:
                alive = []
                for pid in pids:
                    try:
                        os.kill(pid, 0)
                        alive.append(pid)
                    except ProcessLookupError:
                        pass
                if not alive:
                    break
                time.sleep(.1)
            assert not alive, f"scenario leaked children: {alive}"
        finally:
            server.terminate()
            server.wait(timeout=10)
            backend_log.close()
    print("Desktop scenario checks passed.")


if __name__ == "__main__":
    main()
