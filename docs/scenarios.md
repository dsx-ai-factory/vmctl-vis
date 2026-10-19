# Desktop scenarios

Run a sequence of app actions, terminal commands, and assertions while recording
the desktop app:

```sh
cargo run --release -- --scenario examples/scenarios/editor.yaml
```

Install FFmpeg with the `libx264` encoder on the desktop host. An alternate binary
can be selected with `--scenario-ffmpeg /path/to/ffmpeg`. Set
`recording.enabled: false` for screenshots and reports without video or FFmpeg.
The app requires a working display and GPU renderer. The browser launcher does
not accept scenarios yet.

`--scenario` is exclusive with normal input files, `--demo`, and headless export
flags. Without it, no driver or recorder is constructed and FFmpeg is not invoked.
Normal user layout, theme, window geometry, and preferences are isolated from
the scenario workspace.

## Configuration

```yaml
version: 1
name: service-demo
source: ../02-first-service/vm.yaml
presentation:
  viewport: [1500, 960]
  theme: dark
  pacing: demo
recording:
  enabled: true
  fps: 30
  output: ../../artifacts/scenarios
defaults:
  timeout: 30s
steps:
  - id: connect
    timeout: 2m
    terminal.open:
      resource: {kind: vm, name: tutorial-02-client}
      as: client
  - terminal.run:
      terminal: client
      script: |
        set -eu
        for request in 1 2 3; do
          curl -fsS http://10.102.0.20:8080/
          sleep 1
        done
  - screenshot: requests.png
```

Paths for `source`, `recording.output`, and script files are relative to the
scenario file. Each run creates a new directory under `recording.output`; prior
runs are preserved. `version`, `name`, `source`, and a nonempty `steps` list are
required. Unknown fields/actions, duplicate step IDs, invalid aliases, ambiguous
script sources, and unsupported versions are rejected before execution.

Defaults are a 1500×960 dark workspace, demo pacing, 30 FPS MP4 recording under
`artifacts/scenarios`, and a 30-second action timeout. Durations use `ms`, `s`,
or `m`. Viewport dimensions must be even and between 1050×700 and 3840×2160.
Recording supports 1–60 FPS. FPS is an output cadence; actual captured and
duplicated frame counts are reported separately.

`pacing: demo` inserts a short pause between steps and honors `hold` steps.
`pacing: test` removes those presentation delays. Both wait for the same observed
conditions and preserve action deadlines. Manual pauses suspend action deadlines
and presentation timers; running commands, traffic capture, and recording
continue. Stop, window close, and termination signals finalize a failed run and
release sessions.

## Live demos and stepping

Start with `presentation.start_paused: true` to inspect the workspace before
the first action. The default is `false`, so existing scenarios run unattended.
Compact controls sit at the bottom right, beside the step indicator:

| Control | Behavior |
| --- | --- |
| **Break** | Pause instruction execution immediately, including during a wait. |
| **Next** | Resume or execute one step, wait for its completion, then pause. |
| **Continue** | Resume until the next configured breakpoint or the end. |
| **⋯ → Run to end** | Resume through all remaining steps, ignoring breakpoints. |
| **⋯ → Stop** | Cancel and finalize a failed run. |

Break and Continue share one button, which changes with the playback state.

Add `break: true` to any step to pause **after** that step succeeds. Breakpoints
do not add to the step count. Repeated **Next** clicks let you stop after every
step without adding breakpoints to the file. After stepping through the final
action, the app stays open for inspection; **Continue** finalizes the successful
run. **Next** is disabled at that point.

The bottom bar shows progress and the step's ID and action. `Ready 0/10` means no
step has started; `Paused at 5/10` means step 5 is in progress; `Paused after 5/10`
means step 5 finished. The rest of the app remains interactive while paused.
Terminal processes and traffic are not suspended, and recording includes the
inspection time. A pending action resumes with its remaining timeout budget.
An asynchronous `terminal.run` with `wait: false` finishes its step after sending
the command; use `terminal.wait` to step through the command's completion.

```yaml
presentation:
  start_paused: true
steps:
  - id: inspect-client
    view.focus:
      resource: {kind: vm, name: client}
    break: true
  - hold: 3s
  - terminal.open:
      resource: {kind: vm, name: client}
      as: client
```

For a **timed pause after any action**, follow it with `hold: 3s` (or another
duration such as `500ms` or `2m`). Each hold is a step and contributes to the
counter. Demo pacing records the full hold; test pacing skips it. **Run to end**
still honors holds in demo pacing. A manual Break during a hold freezes its
remaining duration until Next or Continue.

Try the [live editor example](../examples/scenarios/live-editor.yaml):

```sh
cargo run --release -- --scenario examples/scenarios/live-editor.yaml
```

## Actions

Every step has exactly one action, plus optional `id`, `timeout`, and `break` fields.
Resource selectors use `kind` (`vm`, `network`, `device`, `volume`, `image`) and
the declaration's `name`.

| Action | Value |
| --- | --- |
| `view.focus` | `{resource: {kind: vm, name: client}}` |
| `view.fit` | `{}` |
| `panel.open` | `resources`, `properties`, `topology`, `yaml`, `activity`, `terminal`, or `network` |
| `property.set` | `{resource: ..., path: /memory_mib, value: 1024}` |
| `property.expect` | `{resource: ..., path: /memory_mib, equals: 1024}` |
| `wait` | `{resource: ..., state: running}`; requires fresh observation |
| `terminal.open` | `{resource: ..., as: client}`; creates an independent session |
| `terminal.run` | Command, script, or script file; described below |
| `terminal.send` | `{terminal: client, text: "echo hello\r"}`; sends literal UTF-8 input |
| `terminal.key` | `{terminal: client, key: ctrl_c}` |
| `terminal.expect` | `{terminal: client, contains: "expected output"}` |
| `terminal.wait` | Terminal alias; waits for its outstanding tracked command |
| `terminal.close` | Terminal alias; closes its PTY, including a running command |
| `network.capture.start` | `{as: traffic}`; waits for all discovered capture interfaces |
| `network.capture.stop` | Capture alias; waits for the backend to stop it |
| `network.show` | `{capture: traffic, filter: {network: lan, protocol: TCP, vni: 5001, search: client}}`; filter fields are optional |
| `network.expect` | `{capture: traffic, destination_ip: 10.0.0.2, destination_port: 80, min_packets: 1}` |
| `hold` | A presentation duration, such as `3s` |
| `screenshot` | A unique PNG filename, such as `traffic.png` |

`view.focus` selects and frames the resource; terminal creation remains explicit.
Property paths are JSON pointers relative to the selected resource. Fields can
be added to an existing object, but missing parent containers are not invented.
Typed document validation and undo history are retained. Edits stay in the draft;
these actions do not save or deploy the manifest.

`network.expect` also accepts `network`, `protocol`, and `vni`. It sums packets
from matching flows in the current fresh capture snapshot. Capture readiness
does not prove that a matching packet arrived; the assertion does. Only one
stack-wide capture can run at a time. View filters affect display, not assertions
or the backend's capture scope.

## Arbitrary commands and scripts

`terminal.run` takes exactly one of `command`, `script`, or `file`:

```yaml
- terminal.run:
    terminal: client
    command: curl -fsS http://10.102.0.20:8080/

- terminal.run:
    terminal: client
    script: |
      set -eu
      cd /tmp
      printf '%s\n' 'quotes, $variables, and multiline scripts are preserved'
      uname -a

- terminal.run:
    terminal: client
    file: scripts/check_service.py
    interpreter: [python3, -c]
    expect_exit: 0
```

Scripts run through the visible VM terminal, not on the desktop host. Script
files are read as UTF-8 on the host, retained with the run, and sent to the guest.
The default interpreter is `[sh, -c]`; the script is appended as one quoted
argument. Other examples include `[bash, -eu, -c]` and `[node, -e]`. Each run
uses a child interpreter, so `exit` or `exec` does not close the surrounding
interactive shell. The transport requires a POSIX-compatible interactive shell.
Scripts may be up to 128 KiB and cannot contain NUL. Shell quoting and line
continuations preserve long lines without exceeding the PTY's canonical line
limit. The terminal input queue remains bounded.

`expect_exit` defaults to zero. Exit status is matched using a unique, framed
completion marker; shell prompt appearance and echoed command text are not
treated as completion. A mismatched status fails the step immediately.

Use `wait: false` to keep executing steps while a command runs. Each terminal
can have one outstanding tracked command. Use `terminal.wait` before starting
another, or `terminal.close` to end a long-running process explicitly:

```yaml
- terminal.run:
    terminal: client
    command: ping -c 10 10.102.0.20
    wait: false
- network.show: {capture: traffic}
- network.expect:
    capture: traffic
    protocol: ICMP
    min_packets: 1
- terminal.wait: client
```

For interactive programs, combine `wait: false`, `terminal.expect`,
`terminal.send`, and `terminal.key`. Keys are `enter`, `tab`, `escape`, `ctrl_c`,
`ctrl_d`, `up`, `down`, `left`, and `right`. `terminal.send` does not append Enter;
include `\r` or send an `enter` key. Raw input can also set persistent interactive
shell state, for example `text: "export DEMO=1\r"`. A later child interpreter
inherits exported values. An unfinished tracked command at the end fails the
run unless its terminal was explicitly closed.

`terminal.expect` searches bytes received since the last `terminal.run` or
`terminal.send` on that terminal (or since opening it). Matching is literal and
case-sensitive, can span polls, and includes PTY echo and ANSI sequences. Use
exit-status assertions to establish command success. Output retention is bounded
to the latest 1 MiB per observed terminal; an expectation whose cursor has expired
fails explicitly. Command completion is tracked incrementally, independently of
that expectation cursor.

## Artifacts and results

```text
<output>/<run-id>/
  video.mp4
  screenshots/       # named checkpoints and final.png or failure.png
  events.jsonl
  result.json
  scenario.yaml      # supplied config
  source.yaml        # initial manifest
  scripts/           # resolved command/script text, indexed by step
  encoder.log
```

The app exits with zero only after successful execution, session cleanup, and
artifact finalization. Failures return a nonzero exit code with the step ID and
reason. `result.json` records step timings, bounded terminal transcripts, errors,
and recording statistics. A running placeholder is replaced on finalization.
`final.png` and `failure.png` are reserved checkpoint names.
`events.jsonl` also records playback mode changes and completed-step counts;
all artifact timestamps include manual inspection time.

Recording starts before instructions execute. Checkpoints wait for a subsequent
rendered frame and its successful PNG write. The bounded worker queue drops video
samples under load rather than blocking the UI; repeated frames preserve wall
time in the output. Finalization drains the queue and waits for FFmpeg. The capture
contains the egui app surface, excluding the OS cursor, window chrome, and external
dialogs. This prototype has no audio, simulated pointer, camera tweening, or raw
packet export. Its report identifies coverage as `app_actions`: behavior through
the real app/backend, rather than a claim that every widget was clicked.

## Architecture and validation

`crates/scenario` owns the schema, runner, script protocol, artifact lifecycle,
native recording, PNG encoding, and FFmpeg process. `crates/vis` exposes
`automation::Driver` and `automation::Controls`, opaque terminal handles, fresh
resource/traffic observations, and ordinary app operations. It has no dependency
on the scenario crate. The CLI composes the optional driver with the desktop UI.
The browser dependency tree excludes scenario parsing and recording entirely.

The runner uses a supplied control interface, frame time, and an artifact sink.
Future browser support can add a browser artifact/startup adapter inside the
scenario crate. There is no new server automation endpoint or native subprocess
dependency in the UI or document model.

```sh
cargo test --workspace --all-features -- --test-threads=1
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo check -p vmctl-viz-web --target wasm32-unknown-unknown
cargo build --workspace
python3 scripts/check_scenario.py
```

The desktop check uses a real PTY and shell with the existing VM and packet
fixtures. It verifies multiline/file scripts, alternate interpreters, interactive
input, asynchronous commands, property edits, capture visualization, video
decoding, timeout/nonzero-exit/cancellation/encoder failures, and release of
sessions on an external backend. It does not change real infrastructure.
