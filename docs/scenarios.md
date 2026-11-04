<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# Desktop scenarios

Run a sequence of app actions, terminal commands, and assertions while recording
the desktop app:

```sh
cargo run --release -- --scenario examples/scenarios/editor.yaml
```

The [fabric isolation example](../examples/scenarios/fabric/README.md) preserves
a complete remote-lab demo with controller checks, two NFS traffic tests,
VNI-colored traffic, context slides, timed chapters, and a headless recording launcher.
The [demo configuration demo](../examples/scenarios/fabric-demo/README.md)
shows live NICo and fabric `curl | jq` queries, applied switch policy, and a
positive → negative → positive storage test on the prepared lab.

Install FFmpeg with the `libx264` encoder on the desktop host. An alternate binary
can be selected with `--scenario-ffmpeg /path/to/ffmpeg`. Set
`recording.enabled: false` for screenshots and reports without video or FFmpeg.
For headless recording on Linux, install Xvfb and a Vulkan/OpenGL renderer
(Mesa software rendering works), then run:

```sh
vmctl-viz --scenario scenario.yaml --scenario-headless
```

Headless recording captures the private display continuously through FFmpeg's
`x11grab` input. Set `recording.capture_fps` (default 60, maximum 120) for acquisition
and `recording.fps` (default 30) for the final video. Downsampling happens after
capture. The private display prefers a compatible CPU renderer, which avoids the
slow discrete-GPU presentation path on Xvfb. Normal desktop rendering is unchanged.

This creates a private authenticated display at `presentation.viewport`, launches
the same app and scenario, and removes the display afterward. Fullscreen applies
inside that display; the desktop, keyboard focus, and desktop environment are
untouched. Set `--scenario-xvfb /path/to/Xvfb` for a custom executable. SIGINT and
SIGTERM are forwarded so the scenario finalizes evidence and releases sessions.
A regular interactive run requires a working desktop display. The browser
launcher does not accept scenarios yet.

`--scenario` is exclusive with normal input files, `--demo`, and headless export
flags. Without it, no driver or recorder is constructed and FFmpeg is not invoked.
Normal user layout, theme, window geometry, and preferences are isolated from
the scenario workspace.

For a remote backend, keep a local copy of its manifest as the scenario's
`source`, then provide the exact registered host path:

```sh
vmctl-viz --scenario scenario.yaml --backend http://HOST:8787 \
  --scenario-backend-source /remote/path/vm.yaml
```

Connection tokens are off by default. Add `--backend-token TOKEN` when connecting
to a server started with `--require-token`.

The local copy is retained in the run artifacts. The explicit backend path
identifies the live stack and supplies the base for relative resource paths;
it does not copy, register, save, or deploy a manifest. Script files still resolve
relative to the local scenario and run through its visible guest terminals.

To prepare terminals or wait for resources before the video begins, set
`recording.auto_start: false` and add a `recording.start: {}` step. Preparation
still runs exclusively through scenario actions and remains in the event log.
Frame and annotation timestamps are rebased to the actual recording start.
Headless startup waits for the first captured frame before advancing.
Position the graph and set the opening chapter before that step.

## Configuration

```yaml
version: 1
name: service-demo
source: ../02-first-service/vm.yaml
presentation:
  viewport: [1500, 960]
  fullscreen: true
  bottom_height: 0.42
  theme: dark
  pacing: demo
recording:
  enabled: true
  fps: 30
  output: ../../artifacts/scenarios
defaults:
  timeout: 30s
  terminal_clear: true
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

Defaults are a fullscreen dark workspace, 1500×960 video, demo pacing, 30 FPS MP4 recording under
`artifacts/scenarios`, and a 30-second action timeout. Durations use `ms`, `s`,
or `m`. Viewport dimensions must be even and between 1050×700 and 3840×2160.
The final recording supports 1–60 FPS. Headless capture must be at least the output
rate; it retains input timestamps and reports actual capture rate, largest frame
gap, and rendered frame count. A run fails if acquisition falls below 90% of its
requested rate. Interactive recording uses app frame readbacks and reports
captured and duplicated frames separately.

Scenarios start with Resources and Properties closed. The bottom pane occupies
42% of the workspace; set `presentation.bottom_height` to a fraction from 0.15
to 0.75. Property edits open Properties; use `panel.close: properties` afterward.
`presentation.fullscreen: false` uses `viewport` as the initial window size.
With `recording.enabled: false`, the window can be resized and maximized.
Recorded windowed runs keep a fixed size so encoder frame dimensions stay stable.
Fullscreen uses the display's dimensions. Screenshots retain the actual capture
size; video is scaled to `viewport`, preserving its aspect ratio with letterboxing.
`presentation.scale` sets UI pixels per point (default 1.0, range 0.75–2.0);
use 1.5 on a 2560×1440 display for larger terminal text and controls.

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
remaining duration until Next or Continue. The step label shows a countdown,
for example `hold 5s`; that countdown also freezes while paused.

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
| `recording.start` | `{}`; begins capture after scenario preparation when `recording.auto_start: false` |
| `slide` | `{title: Storage isolation, body: "Two VPCs share the fabric."}` or `{image: slides/intro.png}`; full-screen video slide |
| `chapter` | `{title: "Same-VPC access", subtitle: "Host 1 → storage-2 · VNI 3"}`; video annotation until the next chapter |
| `view.deselect` | `{}`; clears resource selection and the focus set |
| `view.focus` | `{resource: {kind: vm, name: client}}` |
| `view.select` | `{resources: [{kind: vm, name: client}, {kind: network, name: lan}, {kind: vm, name: server}], others: hide}`; `others` is `dim` (default) or `hide`; optional `inverse: true` focuses the complement |
| `view.fit` | `{}` for the whole graph, or `{resources: [{kind: vm, name: client}, {kind: vm, name: server}]}` |
| `panel.open` | `resources`, `properties`, `topology`, `yaml`, `activity`, `terminal`, or `network` |
| `panel.close` | Same panel names |
| `panel.maximize` | Same panel names; fills the workspace without changing the dock layout |
| `panel.restore` | `{}`; restores the dock layout |
| `property.set` | `{resource: ..., path: /memory_mib, value: 1024}` |
| `property.expect` | `{resource: ..., path: /memory_mib, equals: 1024}` |
| `wait` | `{resource: ..., state: running}`; requires fresh observation |
| `terminal.open` | `{resource: ..., as: client}`; creates an independent session |
| `terminal.run` | Command, script, or script file; described below |
| `terminal.send` | `{terminal: client, text: "echo hello\r"}`; sends literal UTF-8 input |
| `terminal.key` | `{terminal: client, key: ctrl_c}` |
| `terminal.expect` | `{terminal: client, contains: "expected output"}`; optional `source: command` or `source: terminal` |
| `terminal.wait` | Terminal alias; waits for its outstanding tracked command |
| `terminal.close` | Terminal alias; closes its PTY, including a running command |
| `network.capture.start` | `{as: traffic}`; waits for all discovered capture interfaces |
| `network.capture.stop` | Capture alias; waits for the backend to stop it |
| `network.show` | `{capture: traffic, color_by: vni, filter: {vni: [3, 8], include_related: true}}`; color and filter fields are optional |
| `network.expect` | `{capture: traffic, since: before-attempt, destination_ip: 10.0.0.2, destination_port: 80, min_packets: 1}`; `since` is optional |
| `network.snapshot` | `{capture: traffic, name: before-attempt}`; retains a fresh, unfiltered snapshot in `events.jsonl` |
| `hold` | A presentation duration, such as `3s` |
| `screenshot` | A unique PNG filename, such as `traffic.png` |

`view.focus` selects, zooms in on, and centers the resource. `view.fit` centers
the union of the specified node bounds with padding and fits every requested
node on screen. Both preserve the graph layout and reframe when the dock size
changes; manual panning or zooming releases that framing. Missing nodes fail the
step. Selection restricts traffic highlighting to the selected resource. Use
`view.deselect: {}` before fitting an entire traffic path; `view.fit` by itself
does not clear selection. Terminal creation remains explicit.

`view.select` replaces the focus set with exactly the listed resources. Include
the network and device resources connecting the participating VMs; the view
does not infer paths or add neighboring resources. Selected nodes and the links
between them stay emphasized. Only observed traffic on those links is animated.
`others: dim` preserves the layout and fades other nodes and links;
`others: hide` removes them and fits the remaining topology. Add `inverse: true`
to focus every node outside the listed resources: `others: dim` dims the listed
nodes, and `others: hide` hides them. Inversion defaults to `false`, so existing
scenarios retain their selection behavior. Use `view.fit`
after selection to retain framing across panel changes. An empty `resources`
list, `view.deselect`, or `view.focus` clears the set. Missing resources fail
before changing the view. Capture data and packet assertions remain unfiltered.

The interactive **Focus set** control combines a searchable node checklist,
**Name regex**, **Inverse**, **Dim others**, **Hide others**, **Fit set**, and
**Clear**. Regex matches join checked nodes; the checklist can override matches.
With **Inverse**, the mode labels become **Dim selected** and **Hide selected**,
and **Fit set** frames the complement. This replaces the separate **Hide nodes**
control. Ctrl/Cmd-click or Shift-click toggles nodes in the checklist, starting
with the current selection. Ordinary clicks still open Properties.

`view.select` replaces the whole focus set, including its regex and inversion.
Clearing the set restores manually hidden/shown visibility choices; no separate
name filter remains. Opening a different document clears the set. The
[focus-set scenario](../examples/scenarios/focus-set.yaml) exercises normal and
inverse selection with both dimming and hiding, then restores the full graph.

The VNI field accepts a comma-separated list such as `3,8`. Scenario
`network.show.filter.vni` accepts a number, an array (`[3, 8]`), or a quoted
comma-separated string (`"3,8"`). Entries match with OR; network, protocol, and
search filters still combine with AND. Omit VNI or use an empty list/string to
show all VNIs and untagged traffic. A nonempty list includes untagged traffic
only when `include_related` is enabled and its correlation identifies one of
the selected VNIs. Colors retain each flow's own VNI. Invalid selections fail
scenario validation; invalid UI input matches no traffic. These view filters
do not change capture or the packet assertions in `network.expect`.
Changing a view filter clears the previous flows' animation afterglow. To
show one test across both VNIs, include both endpoint IPs in `search`; this
also matches response traffic in the reverse direction.

`chapter` schedules a video-only title and optional subtitle. FFmpeg composites
these into a reserved band above the app in the final MP4; the app UI and raw
screenshots contain no annotation. Text and timing come entirely from scenario
steps, using recording wall time even across manual pauses. The cue remains
until the next chapter or slide. Set a PASS chapter only after its assertions succeed.

The run retains `annotations.json`, literal text files, caption PNGs under
`captions/`, and `annotations.ffmpeg` so the compositor is reviewable. Chapters
are laid out and rasterized with bundled fonts before execution. A title or
subtitle that does not fit fails startup; shorten it or use a slide.
Text is literal, without shell or FFmpeg expression expansion.
Composition preserves the requested video dimensions and
scales the app to fit below the band. Runs without chapter actions do not add a
band. Headless recordings still downsample to their configured output FPS. With recording disabled, cues are retained as
artifacts without changing screenshots.

### Full-screen slides

Insert a `slide` anywhere in the sequence, followed by a `hold` for reading time.
The slide fills the final video until the next `slide` or `chapter`. A `chapter`
returns to the app with its caption. Slides do not execute commands or pause
already-running guest workloads; place them before starting a workload when the
audience should see the whole test.

```yaml
- slide:
    title: Storage access across two VPCs
    body: |
      Host 1 and Storage 2 share VNI 3. Host 2 uses VNI 8.

      NICo assigns compute. fabric attaches storage.
      Each VPC uses the same VNI in both controllers.

      Same VPC: reads succeed.
      Different VPC: connections are blocked.
- hold: 15s
- chapter: {title: "Test 1 · Same VPC"}

# A prepared PNG can be used as a slide too.
- slide: {image: slides/results.png}
- hold: 6s
- chapter: {title: Results}
```

Text slides wrap automatically and preserve paragraph breaks. Titles may contain
up to 120 characters and bodies up to 2,000; text that cannot fit at a readable
size fails during startup. Text is literal, with no Markdown or expression
expansion. Image slides take a static PNG up to 16 MiB and 16 megapixels, resolved
relative to the scenario file. Images fit the video without cropping or stretching.
Use either `title` with an optional `body`, or `image`.

For a slide on the very first video frame, set `recording.auto_start: false`,
place the `slide` immediately before `recording.start`, and put its `hold` after
the start step. With test pacing, holds are skipped as usual. Manual pauses extend
the slide's video time.

The run retains prepared PNGs under `slides/`, including text-slide previews,
and records cue times in `annotations.json`. Like chapters, slides appear only
in the composed video; the live app and raw screenshots stay unchanged. PNGs are
prepared even when recording is disabled.

### Property and traffic assertions

Property paths are JSON pointers relative to the selected resource. Fields can
be added to an existing object, but missing parent containers are not invented.
Typed document validation and undo history are retained. Edits stay in the draft;
these actions do not save or deploy the manifest.

`network.expect` also accepts `network`, `protocol`, `source_ip`, and `vni`.
It counts matching packet increments after a baseline, rather than retained
traffic from earlier workloads. Without `since`, the first fresh snapshot
observed by that assertion establishes its baseline. To include a short workload
that finishes before the assertion, take a named `network.snapshot` before
starting the workload and use `since: snapshot-name`. Names must be unique within
each capture and cannot refer to a previous capture session.
Successful and timed-out packet assertions retain their last observed counter
deltas, matching flows, baseline timestamp, and eviction count in the step result.
Evicted rows can reduce the observed packet count; they cannot satisfy an assertion.
Optional `source_vm` and `destination_vm` match the VM attributed at the capture
point, not the inner IP's eventual owner. For example, `network: tor-link` with
`destination_vm: nico-fabric-demo-tor2` requires actual receipt at ToR 2.
Capture readiness
does not prove that a matching packet arrived; the assertion does. Only one
stack-wide capture can run at a time. View filters affect display, not assertions
or the backend's capture scope. `network.show.color_by` accepts `network` or
`vni`. The filter accepts `network`, `protocol`, `vni`, `search`, and
`include_related` (default false). Related traffic includes untagged flows
correlated with the selected VNI; it does not rewrite packet metadata or satisfy
an assertion requiring an observed VNI. Colors remain stable across filters.
When the run ends, recording stops on the final evidence frame before session cleanup.

## Arbitrary commands and scripts

`terminal.run.clear: true` clears the visible terminal and homes the cursor
immediately before running the interpreter. It preserves transcripts and
assertion history. `defaults.terminal_clear` applies this to every command
(default `false`); an individual command's `clear` overrides it.

`terminal.run` takes exactly one of `command`, `script`, or `file`:

```yaml
- terminal.run:
    terminal: client
    clear: true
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
`ctrl_d`, `up`, `down`, `left`, and `right`. `terminal.send.focus: false` sends
input without opening or focusing Terminal, preserving the current graph view.
The default is `true`; an empty `text` can focus a terminal without sending input.
`terminal.send` does not append Enter;
include `\r` or send an `enter` key. Raw input can also set persistent interactive
shell state, for example `text: "export DEMO=1\r"`. A later child interpreter
inherits exported values. An unfinished tracked command at the end fails the
run unless its terminal was explicitly closed.

`terminal.expect` defaults to the latest tracked command's output when available.
A framed start marker excludes the shell's echo of the submitted script; the
completion marker and subsequent prompt are also excluded. `source: command`
requires this output explicitly, including after `terminal.wait`. Before any
tracked command, or after raw input to an idle shell, the default is terminal
output. Set `source: terminal` to explicitly match raw PTY bytes, including
command echo and shell prompts.

Both sources search from the last `terminal.run` or `terminal.send` (or terminal
opening for raw output). Sending input to an outstanding command advances its
output cursor without losing completion tracking. Matching is literal and
case-sensitive, can span polls, and includes ANSI sequences. Interactive input
may still be echoed by the guest; use `stty -echo` when those bytes must not match.
Use exit-status assertions to establish command success. Each output buffer
retains the latest 1 MiB; an expired expectation cursor fails explicitly.

Existing scenarios that intentionally match echoed commands should select
`source: terminal`. Packet checks for already-completed workloads should use
an explicit `network.snapshot` baseline.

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
  slides/            # prepared text and image slides, indexed by step
  captions/          # measured chapter previews, indexed by step
  encoder.log
```

The app exits with zero only after successful execution, session cleanup, and
artifact finalization. Failures return a nonzero exit code with the step ID and
reason. `result.json` records step timings, bounded terminal transcripts, errors,
and recording statistics. A running placeholder is replaced on finalization.
`terminal_sessions` retains each session separately with its alias and opening
step. `terminal_transcripts` concatenates sessions under their alias for existing
consumers; closing and reopening an alias never discards its earlier evidence.
`final.png` and `failure.png` are reserved checkpoint names.
`events.jsonl` also records playback mode changes and completed-step counts;
all artifact timestamps include manual inspection time.
`result.json.presentation` records the observed fullscreen state, window and
monitor sizes in points, and pixels per point. Fullscreen runs wait for the
window to reach the monitor size before capturing frames or executing steps.

Recording starts before instructions execute unless `recording.auto_start` is
disabled. Checkpoints wait for a subsequent rendered frame and its successful PNG
write. Interactive recording uses a bounded worker queue: it drops video samples
under load rather than blocking the UI, and repeated frames preserve wall time in
the output. Headless recording captures the private display continuously and
checks its measured acquisition rate. Finalization drains the encoder and waits
for FFmpeg. The capture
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
python3 scripts/check_scenario.py --xvfb /usr/bin/Xvfb
```

The desktop check uses a real PTY and shell with the existing VM and packet
fixtures. It verifies multiline/file scripts, alternate interpreters, interactive
input, asynchronous commands, property edits, capture visualization, video
decoding, timeout/nonzero-exit/cancellation/encoder failures, and release of
sessions on an external backend. It does not change real infrastructure.
Linux x64 CI runs this check with 30 FPS capture. Rust tests also generate and
load all three fabric variants, including their scripts, slides, and captions;
the desktop check exercises their concurrent prepare/start/wait terminal pattern.
