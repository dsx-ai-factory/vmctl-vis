#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Desktop scenarios with real PTYs, fixture traffic, video decoding, and failures.

Requires FFmpeg and `cargo build --workspace`; use --xvfb for headless runs. No VMs change.
"""
import argparse
import json
import os
import re
from pathlib import Path
import shutil
import shlex
import signal
import struct
import subprocess
import sys
import tempfile
import time
import zlib

from backend_connection import parse_launcher

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, default=ROOT / "target/debug/vmctl-vis")
    parser.add_argument("--server", type=Path, default=ROOT / "target/debug/vmctl-vis-server")
    parser.add_argument("--out", type=Path, default=ROOT / "artifacts/scenario-check")
    parser.add_argument("--xvfb", type=Path, help="Run every scenario on a private Xvfb display")
    parser.add_argument("--capture-fps", type=int, choices=range(30, 121), default=60,
                        help="Private display capture rate (default: 60)")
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
        (fixture / "related-traffic").touch()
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
        # A deliberately wide slide checks letterboxing and literal asset paths.
        def chunk(kind, data):
            return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
        image = fixture / "slides/custom '[intro].png"
        image.parent.mkdir()
        image.write_bytes(b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">IIBBBBB", 640, 320, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress((b"\0" + b"\xff\0\0" * 640) * 320))
            + chunk(b"IEND", b""))
        environment = {**os.environ, "XDG_CONFIG_HOME": str(fixture / "settings")}
        backend_log = (args.out / "backend.log").open("w")
        server = subprocess.Popen([str(args.server), str(source), "--listen", "127.0.0.1:0", "--vm-bin", str(wrapper), "--capture-bin", str(fixture / "fake_tcpdump.py")],
                                  stdout=subprocess.PIPE, stderr=backend_log, text=True, env=environment)
        try:
            line = server.stdout.readline().strip()
            assert line.startswith("Launcher: "), line
            origin, token = parse_launcher(line.removeprefix("Launcher: "))

            def run(name, steps, *, success=True, video=True, stop=False, ffmpeg=None,
                    source_file="vm.yaml", backend_source=None, fullscreen=False, manual=False):
                config = {"version": 1, "name": name, "source": source_file,
                          "presentation": {"viewport": [1280, 800], "fullscreen": fullscreen, "pacing": "demo" if video else "test"},
                          "recording": {"enabled": video, "auto_start": not manual, "output": str(args.out / name), "fps": 30, "capture_fps": args.capture_fps},
                          "defaults": {"timeout": "15s", "terminal_clear": True}, "steps": steps}
                path = fixture / f"{name}.yaml"
                path.write_text(json.dumps(config, indent=2))
                command = [str(args.bin), "--scenario", str(path), "--backend", origin]
                if token:
                    command.extend(["--backend-token", token])
                if args.xvfb:
                    command.extend(["--scenario-headless", "--scenario-xvfb", str(args.xvfb.resolve())])
                if ffmpeg:
                    command.extend(["--scenario-ffmpeg", str(ffmpeg)])
                if backend_source:
                    command.extend(["--scenario-backend-source", str(backend_source)])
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
                if args.xvfb:
                    displays = re.findall(r"Headless display: :(\d+)", stdout)
                    assert len(displays) == 1, (name, stdout, stderr)
                    assert not Path('/tmp/.X11-unix/X' + displays[0]).exists(), 'virtual display leaked'
                runs = set(output.glob("*")) - previous
                assert len(runs) == 1, (name, runs, stderr)
                result_dir = runs.pop()
                result = json.loads((result_dir / "result.json").read_text())
                assert (process.returncode == 0) == success, (name, process.returncode, result, stderr)
                assert result["status"] == ("passed" if success else "failed"), result
                assert result["name"] == name, result
                assert result["presentation"]["headless"] == bool(args.xvfb), result
                if stop:
                    assert "Stopped" in result["error"], result
                    assert len(result["steps"]) == 1 and result["steps"][0]["status"] == "failed", result
                if not ffmpeg or not video:
                    checkpoint = result_dir / "screenshots" / ("final.png" if success else "failure.png")
                    png = checkpoint.read_bytes()
                    assert png[:8] == b"\x89PNG\r\n\x1a\n", checkpoint
                    dimensions = struct.unpack(">II", png[16:24])
                    if fullscreen:
                        presentation = result["presentation"]
                        assert presentation["fullscreen"] is True, presentation
                        assert dimensions == tuple(round(value * presentation["pixels_per_point"]) for value in presentation["window_points"]), (dimensions, presentation)
                        if presentation["monitor_points"]:
                            assert all(abs(a - b) <= 2 for a, b in zip(presentation["window_points"], presentation["monitor_points"])), presentation
                    else:
                        assert dimensions == (1280, 800), checkpoint
                if video and not ffmpeg:
                    info = json.loads(subprocess.check_output(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height,nb_frames:format=duration", "-of", "json", str(result_dir / "video.mp4")]))
                    assert info["streams"][0]["width"] == 1280 and info["streams"][0]["height"] == 800, info
                    assert int(info["streams"][0]["nb_frames"]) > 1, info
                    subprocess.run(["ffmpeg", "-v", "error", "-i", str(result_dir / "video.mp4"), "-f", "null", "-"], check=True, timeout=30)
                    assert abs(float(info["format"]["duration"]) - result["recording"].get("duration_seconds", result["duration_seconds"])) < 1., (info, result)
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
                {"view.fit": {}},
                {"panel.maximize": "topology"},
                {"screenshot": "input-before.png"},
                {"terminal.send": {"terminal": "shell", "text": "yes\r", "focus": False}},
                {"terminal.wait": "shell"},
                {"screenshot": "input-after.png"},
                {"panel.restore": {}},
                {"network.capture.start": {"as": "traffic"}},
                {"view.fit": {}},
                {"terminal.run": {"terminal": "shell", "script": "for n in 1 2 3 4 5; do printf 'traffic %s\\n' \"$n\"; sleep .4; done\nprintf 'traffic-complete\\n'", "wait": False}},
                {"network.show": {"capture": "traffic", "color_by": "vni", "filter": {"vni": "5001,5002", "include_related": True}}},
                {"network.expect": {"capture": "traffic", "destination_ip": "10.0.0.2", "destination_port": 80, "min_packets": 1}},
                {"network.snapshot": {"capture": "traffic", "name": "observed-traffic"}},
                {"view.deselect": {}},
                {"chapter": {"title": "VNI traffic", "subtitle": "5001,5002 · Related traffic"}},
                {"panel.maximize": "network"},
                {"screenshot": "network-full.png"},
                {"panel.restore": {}},
                {"terminal.wait": "shell"},
                {"hold": "1s"},
                {"screenshot": "traffic.png"},
                {"network.capture.stop": "traffic"},
                {"panel.close": "properties"},
                {"view.fit": {"resources": [{"kind": "vm", "name": "app"}, {"kind": "vm", "name": "worker"}]}},
                {"panel.open": "terminal"},
                {"screenshot": "terminal.png"},
            ])
            assert len(result["steps"]) == 41, result
            def graph_pixels(name):
                return subprocess.check_output(["ffmpeg", "-v", "error", "-i",
                    str(directory / "screenshots" / name), "-vf", "crop=1280:700:0:0",
                    "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
            assert graph_pixels("input-before.png") == graph_pixels("input-after.png"), "terminal.send changed the graph view"
            snapshots = [e for e in map(json.loads, (directory / "events.jsonl").read_text().splitlines())
                         if e["event"] == "network_snapshot"]
            assert len(snapshots) == 1 and snapshots[0]["name"] == "observed-traffic", snapshots
            assert snapshots[0]["snapshot"]["flows"], snapshots
            cues = json.loads((directory / "annotations.json").read_text())
            assert len(cues) == 1 and cues[0]["title"] == "VNI traffic", cues
            assert result["recording"]["annotations"] == 1, result
            if args.xvfb:
                assert result["recording"]["capture"] == "private_display", result
                # Frame rates measure the machine running the check as much as
                # the application: report them, and require none.
                print("complete: rendered {:.1f} FPS, captured {:.1f} of {} FPS".format(
                    result["recording"]["rendered_fps"], result["recording"]["actual_capture_fps"],
                    args.capture_fps), flush=True)
            assert (directory / "annotations/0-title.txt").read_text() == "VNI traffic"
            # The top video band is empty before its cue and contains text after
            # it. The raw screenshot keeps the full-size app, without that band.
            def band_text_pixels(at):
                pixels = subprocess.check_output(["ffmpeg", "-v", "error", "-ss", str(at),
                    "-i", str(directory / "video.mp4"), "-frames:v", "1", "-vf", "crop=1280:72:0:0",
                    "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
                return sum(min(pixels[i:i+3]) > 170 for i in range(0, len(pixels), 3))
            assert band_text_pixels(cues[0]["start"] - .5) < 10
            assert band_text_pixels(cues[0]["start"] + .5) > 100
            assert (directory / "scripts/step-9.txt").read_text().startswith("print("), "script file was not retained"
            focus_resources = [{"kind": "vm", "name": "app"}, {"kind": "network", "name": "lan"}]
            focus_dir, _ = run("focus-set", [
                {"network.capture.start": {"as": "traffic"}},
                {"panel.maximize": "topology"},
                {"view.select": {"resources": focus_resources, "others": "dim"}},
                {"view.fit": {}},
                {"screenshot": "dim.png"},
                {"view.select": {"resources": focus_resources, "others": "hide"}},
                {"view.fit": {}},
                {"screenshot": "hide.png"},
                # Hiding a network never removes its observed packet evidence.
                {"network.expect": {"capture": "traffic", "network": "fabric", "min_packets": 1}},
                {"view.deselect": {}},
                {"view.fit": {}},
                {"screenshot": "restored.png"},
                {"network.capture.stop": "traffic"},
            ], video=False)
            assert len({(focus_dir / "screenshots" / name).read_bytes()
                        for name in ("dim.png", "hide.png", "restored.png")}) == 3
            _, invalid_set = run("focus-set-missing", [
                {"view.select": {"resources": focus_resources + [{"kind": "vm", "name": "missing"}],
                                 "others": "hide"}},
            ], success=False, video=False)
            assert "graph node not found: missing" in invalid_set["error"], invalid_set
            run("fullscreen", [{"view.focus": {"resource": {"kind": "vm", "name": "app"}}}, {"hold": "1s"}], fullscreen=True)
            prepared_dir, prepared = run("prepared", [
                {"hold": "2s"},
                {"slide": {"title": "Ready & <safe>", "body": "Literal %{n} · 100% · 'quotes'\n\nHost 1 → Storage 2"}},
                {"recording.start": {}},
                {"hold": "1s"},
                {"chapter": {"title": "Test 1"}},
                {"hold": "1s"},
                {"slide": {"image": str(image.relative_to(fixture))}},
                {"hold": "1s"},
                {"chapter": {"title": "Test 2"}},
                {"hold": "1s"},
            ], manual=True)
            assert prepared["recording"]["capture_start_seconds"] >= 2, prepared
            assert prepared["duration_seconds"] - prepared["recording"]["duration_seconds"] >= 1.5
            cues = json.loads((prepared_dir / "annotations.json").read_text())
            assert cues[0]["start"] == 0, cues
            assert len(cues) == 4 and cues[0]["image"] == "slides/step-2.png", cues
            assert (prepared_dir / cues[2]["image"]).read_bytes() == image.read_bytes()
            def frame_pixels(at):
                return subprocess.check_output(["ffmpeg", "-v", "error", "-ss", str(at),
                    "-i", str(prepared_dir / "video.mp4"), "-frames:v", "1",
                    "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
            def pixel(pixels, x, y):
                offset = (y * 1280 + x) * 3
                return pixels[offset:offset+3]
            first = frame_pixels(0)
            assert len(first) == 1280 * 800 * 3
            assert all(abs(a - b) < 5 for a, b in zip(pixel(first, 10, 10), (16, 24, 32)))
            assert sum(min(first[i:i+3]) > 170 for i in range(0, len(first), 3)) > 1000
            middle = frame_pixels(cues[2]["start"] + .3)
            assert pixel(middle, 640, 400)[0] > 240 and max(pixel(middle, 640, 400)[1:]) < 10
            assert all(abs(a - b) < 5 for a, b in zip(pixel(middle, 640, 20), (16, 24, 32)))
            after = frame_pixels(cues[3]["start"] + .3)
            assert pixel(after, 640, 400)[0] < 200, "slide did not return to the app"
            _, missing = run("missing-node", [{"view.fit": {"resources": [{"kind": "vm", "name": "missing"}]}}], success=False, video=False)
            assert "graph node not found" in missing["error"]
            (fixture / "local-copy.yaml").write_bytes(original)
            wait_running = {"timeout": "2s", "wait": {"resource": {"kind": "vm", "name": "app"}, "state": "running"}}
            run("unbound-source", [wait_running], source_file="local-copy.yaml", success=False, video=False)
            directory, result = run("remote-source", [wait_running, open_shell,
                {"terminal.run": {"terminal": "shell", "file": "script.py", "interpreter": ["python3", "-c"]}}],
                source_file="local-copy.yaml", backend_source=source, video=False)
            assert (directory / "source.yaml").read_bytes() == original
            assert result["source"] == str(source)
            _, result = run("command-failure", [open_shell, {"terminal.run": {"terminal": "shell", "command": "exit 9"}}], success=False)
            assert "expected exit 0, got 9" in result["error"], result
            _, result = run("command-timeout", [open_shell, {"timeout": "300ms", "terminal.run": {"terminal": "shell", "command": "sleep 30"}}], success=False, video=False)
            assert "Timed out" in result["error"], result
            no_video_dir, _ = run("without-ffmpeg", [
                {"slide": {"title": "No recording", "body": "Prepared slide preview"}},
                {"hold": "15s"}, {"chapter": {"title": "App"}}, {"view.fit": {}}
            ], video=False, ffmpeg=fixture / "missing-ffmpeg")
            assert (no_video_dir / "slides/step-1.png").exists()
            # Captured history must not stand in for a later workload.
            pause = shlex.quote(str(fixture / "pause-packets"))
            _, result = run("historical-packets", [
                open_shell,
                {"network.capture.start": {"as": "traffic"}},
                {"network.snapshot": {"capture": "traffic", "name": "before-workload"}},
                {"terminal.run": {"terminal": "shell", "command": f"sleep .5; touch {pause}; sleep .5"}},
                {"network.expect": {"capture": "traffic", "since": "before-workload", "destination_port": 80}},
                {"id": "no-new-packets", "timeout": "600ms", "network.expect": {"capture": "traffic", "destination_port": 80}},
            ], success=False, video=False)
            assert result["steps"][-2]["evidence"]["packets"] > 0, result
            assert result["steps"][-1]["evidence"]["packets"] == 0, result
            assert "Timed out" in result["error"], result
            (fixture / "pause-packets").unlink()
            _, result = run("echo-only-expect", [
                open_shell,
                {"terminal.run": {"terminal": "shell", "command": "true # NEVER_PRINTED"}},
                {"terminal.expect": {"terminal": "shell", "contains": "NEVER_PRINTED", "source": "terminal"}},
                {"timeout": "300ms", "terminal.expect": {"terminal": "shell", "contains": "NEVER_PRINTED"}},
            ], success=False, video=False)
            assert result["steps"][-2]["status"] == "passed", result
            assert "Timed out" in result["error"], result
            _, result = run("reused-terminal-alias", [
                open_shell,
                {"terminal.run": {"terminal": "shell", "command": "printf FIRST_SESSION"}},
                {"terminal.close": "shell"},
                open_shell,
                {"terminal.run": {"terminal": "shell", "command": "printf SECOND_SESSION"}},
            ], video=False)
            assert len(result["terminal_sessions"]) == 2, result
            assert "FIRST_SESSION" in result["terminal_sessions"][0]["transcript"], result
            assert "SECOND_SESSION" in result["terminal_sessions"][1]["transcript"], result
            assert all(text in result["terminal_transcripts"]["shell"] for text in ("FIRST_SESSION", "SECOND_SESSION"))
            # The workloads prepare concurrently, then await separate
            # scenario inputs before producing output and completing.
            handshakes = []
            for alias, vm in (("host1", "app"), ("host2", "worker")):
                handshakes.extend([
                    {"terminal.open": {"resource": {"kind": "vm", "name": vm}, "as": alias}},
                    {"terminal.run": {"terminal": alias, "command": "stty -echo"}},
                    {"terminal.run": {"terminal": alias, "script": "printf 'Traffic READY\\n'; read start; printf 'RUNNING\\n'; sleep .4; printf 'PASS\\n'", "wait": False}},
                    {"terminal.expect": {"terminal": alias, "contains": "Traffic READY", "source": "command"}},
                ])
            for alias in ("host1", "host2"):
                handshakes.extend([
                    {"terminal.send": {"terminal": alias, "text": "start\r", "focus": False}},
                    {"terminal.expect": {"terminal": alias, "contains": "RUNNING", "source": "command"}},
                    {"terminal.wait": alias},
                    {"terminal.expect": {"terminal": alias, "contains": "PASS", "source": "command"}},
                ])
            run("workload-handshakes", handshakes, video=False)
            if args.xvfb:
                slow_encoder = fixture / "slow-ffmpeg"
                slow_encoder.write_text(f"#!{sys.executable}\nimport os, sys, time\n"
                    "if 'x11grab' in sys.argv: time.sleep(2)\n"
                    f"os.execv({shutil.which('ffmpeg')!r}, ['ffmpeg'] + sys.argv[1:])\n")
                slow_encoder.chmod(0o755)
                directory, result = run("recording-start-barrier", [
                    open_shell,
                    {"slide": {"title": "Opening"}},
                    {"recording.start": {}},
                    {"chapter": {"title": "Evidence"}},
                    {"terminal.run": {"terminal": "shell", "command": "printf EARLY_EVIDENCE"}},
                    {"hold": "1s"},
                ], manual=True, ffmpeg=slow_encoder)
                started = result["recording"]["capture_start_seconds"]
                recording = next(step for step in result["steps"] if step["action"] == "recording.start")
                assert recording["finished"] >= started, result
                assert all(step["started"] >= started for step in result["steps"][3:]), result
                subprocess.run(["ffmpeg", "-v", "error", "-i", str(directory / "video.mp4"),
                                "-f", "null", "-"], check=True, timeout=30)
            run("cancelled", [{"hold": "30s"}], success=False, stop=True)
            if args.xvfb:
                missing_display = subprocess.run([str(args.bin), '--scenario', str(fixture / 'fullscreen.yaml'),
                    '--scenario-headless', '--scenario-xvfb', str(fixture / 'missing-Xvfb')],
                    capture_output=True, text=True, timeout=10)
                assert missing_display.returncode != 0
                assert 'Cannot start Xvfb' in missing_display.stderr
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
