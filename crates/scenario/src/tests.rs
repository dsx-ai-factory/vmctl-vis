// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;

fn config(steps: &str) -> Result<Config> {
    Config::parse(&format!(
        "version: 1\nname: check\nsource: vm.yaml\nsteps:\n{steps}"
    ))
}
#[test]
fn view_select_accepts_exact_sets_and_rejects_invalid_modes_and_fields() {
    use vmctl_viz_vis::automation::OtherNodes;
    for (field, expected, inverse) in [
        ("", OtherNodes::Dim, false),
        (", others: dim", OtherNodes::Dim, false),
        (", others: hide", OtherNodes::Hide, false),
        (", others: hide, inverse: false", OtherNodes::Hide, false),
        (", others: hide, inverse: true", OtherNodes::Hide, true),
        (", inverse: true", OtherNodes::Dim, true),
    ] {
        let c = config(&format!("  - view.select: {{resources: [{{kind: vm, name: app}}, {{kind: network, name: lan}}]{field}}}")).unwrap();
        let Action::Select(selection) = &c.steps[0].action else {
            panic!()
        };
        assert_eq!(selection.resources.len(), 2);
        assert_eq!(selection.others, expected);
        assert_eq!(selection.inverse, inverse);
        assert_eq!(c.steps[0].action.name(), "view.select");
    }
    assert!(config("  - view.select: {resources: []}").is_ok());
    for invalid in [
        "  - view.select: {}",
        "  - view.select: {resources: [], others: hidden}",
        "  - view.select: {resources: [], typo: true}",
        "  - view.select: {resources: [], inverse: maybe}",
        "  - view.select: {resources: [{kind: typo, name: app}]}",
    ] {
        assert!(config(invalid).is_err(), "accepted {invalid}");
    }
}
#[test]
fn config_accepts_multiline_commands_and_rejects_ambiguous_or_unknown_actions() {
    let config = config("  - terminal.open: {resource: {kind: vm, name: app}, as: shell}\n  - terminal.run:\n      terminal: shell\n      script: |\n        printf '%s\\n' 'hello world'\n        exit 3\n      expect_exit: 3\n").unwrap();
    let Action::RunTerminal(run) = &config.steps[1].action else {
        panic!()
    };
    assert!(run.script.as_ref().unwrap().contains("exit 3\n"));
    for steps in [
        "  - view.unknown: {}",
        "  - view.fit: {}\n    typo: 3",
        "  - wait: {resource: {kind: vm, name: app}, state: running, typo: true}",
        "  - terminal.run: {terminal: missing, command: echo hi}",
        "  - screenshot: ../escape.png",
        "  - screenshot: final.png",
        "  - screenshot: one.png\n  - screenshot: one.png",
        "  - id: duplicate\n    view.fit: {}\n  - id: duplicate\n    view.fit: {}",
        "  - hold: -1s",
        "  - timeout: 0s\n    view.fit: {}",
        "  - break: 'true'\n    view.fit: {}",
        "  - break: true",
        "  - network.snapshot: {capture: missing, name: test}",
        "  - network.capture.start: {as: traffic}\n  - network.snapshot: {capture: traffic, name: ''}",
    ] {
        assert!(super::tests::config(steps).is_err(), "accepted {steps}");
    }
    assert!(super::tests::config("  - terminal.open: {resource: {kind: vm, name: app}, as: s}\n  - terminal.run: {terminal: s, command: hi, script: hi}").is_err());
}

#[test]
fn vni_filter_accepts_single_list_or_csv_and_rejects_invalid_selections() {
    let scenario = |value: &str| {
        config(&format!(
            "  - network.capture.start: {{as: traffic}}\n  - network.show: {{capture: traffic, filter: {{vni: {value}}}}}"
        ))
    };
    for (value, expected) in [
        ("3", "3"),
        ("[8, 3, 8]", "3,8"),
        ("' 3, 8 '", "3,8"),
        ("[]", ""),
        ("''", ""),
        ("null", ""),
        ("16777215", "16777215"),
    ] {
        let config = scenario(value).unwrap();
        let Action::ShowNetwork(show) = &config.steps[1].action else {
            panic!()
        };
        assert_eq!(show.filter.vni.to_string(), expected);
    }
    for invalid in [
        "'3,'",
        "'3,no'",
        "'3 8'",
        "'3,,8'",
        "[3, -1]",
        "[3, 16777216]",
        "3.5",
        "true",
    ] {
        assert!(scenario(invalid).is_err(), "accepted {invalid}");
    }
}
#[test]
fn slides_accept_text_or_images_and_reject_ambiguous_content() {
    for steps in [
        "  - slide: {title: Intro, body: \"First line\\n\\nNext paragraph\"}",
        "  - slide: {title: Intro}",
        "  - slide: {image: 'slides/my intro.png'}",
    ] {
        assert!(config(steps).is_ok(), "{steps}");
    }
    for steps in [
        "  - slide: {}",
        "  - slide: {title: ''}",
        "  - slide: {title: Intro, image: intro.png}",
        "  - slide: {image: intro.png, body: text}",
        "  - slide: {image: ''}",
        "  - slide: {title: Intro, typo: text}",
        "  - slide: {title: Intro, body: \"bad\\u0000text\"}",
    ] {
        assert!(config(steps).is_err(), "accepted {steps}");
    }
}
#[test]
fn pointers_edit_values_without_creating_missing_parent_paths() {
    let mut value = json!({"nics":[{"network":"a"}], "env":{}});
    set_property(&mut value, "/nics/0/network", json!("b")).unwrap();
    set_property(&mut value, "/env/a~1b~0c", json!("value")).unwrap();
    assert_eq!(value["nics"][0]["network"], "b");
    assert_eq!(value["env"]["a/b~c"], "value");
    assert!(set_property(&mut value, "/missing/child", json!(1)).is_err());
    assert!(set_property(&mut value, "/nics/5", json!({})).is_err());
}
#[test]
fn completion_requires_raw_framing_and_the_matching_command() {
    let command = script::command("exit 7", &["sh".into(), "-c".into()], "one", false);
    let mut output = script::Output::new("one");
    output.push(command.as_bytes());
    assert_eq!(output.result, None);
    output.push(b"\x1eone-start\x1f\r\x1b[2K\x1etwo:0\x1f\r\n\x1eone:7");
    assert_eq!(output.result, None);
    output.push(b"\x1f");
    assert_eq!(output.result, Some(7));
    let mut output = script::Output::new("one");
    output.push(b"\x1eone-start\x1f\r\x1b[2K\x1eone:not-an-exit\x1f\r\n\x1eone:0\x1f");
    assert_eq!(output.result, Some(0));
}

#[test]
fn command_output_excludes_echo_and_handles_every_marker_split() {
    let transport = script::command(
        "true # NEVER_PRINTED",
        &["sh".into(), "-c".into()],
        "one",
        false,
    );
    let bytes =
        format!("{transport}\x1eone-start\x1f\r\x1b[2Kactual output\r\n\x1eone:7\x1f\r\x1b[2K$ ");
    for chunk in 1..=bytes.len() {
        let mut output = script::Output::new("one");
        for bytes in bytes.as_bytes().chunks(chunk) {
            output.push(bytes);
        }
        assert_eq!(
            output.after(0).unwrap(),
            b"actual output\r\n",
            "chunk {chunk}"
        );
        assert_eq!(output.result, Some(7));
    }
}

#[test]
fn command_completion_survives_output_retention_and_send_cursors() {
    let mut output = script::Output::new("one");
    output.push(b"\x1eone-start\x1f\r\x1b[2KREADY");
    let cursor = output.cursor();
    output.push(b"RUNNING");
    assert_eq!(output.after(cursor).unwrap(), b"RUNNING");
    output.push(&vec![b'x'; 1024 * 1024]);
    output.push(b"\x1eone:0\x1f");
    assert_eq!(output.result, Some(0));
    assert!(output.after(cursor).is_err());
}

#[test]
fn network_baselines_are_named_and_scoped_to_the_active_capture() {
    let prefix = "  - network.capture.start: {as: traffic}\n  - network.snapshot: {capture: traffic, name: before}\n";
    assert!(
        config(&format!(
            "{prefix}  - network.expect: {{capture: traffic, since: before}}\n"
        ))
        .is_ok()
    );
    for suffix in [
        "  - network.expect: {capture: traffic, since: unknown}",
        "  - network.snapshot: {capture: traffic, name: before}",
        "  - network.capture.stop: traffic\n  - network.capture.start: {as: traffic}\n  - network.expect: {capture: traffic, since: before}",
    ] {
        assert!(config(&format!("{prefix}{suffix}")).is_err());
    }
}
#[cfg(unix)]
#[test]
fn arbitrary_script_arguments_survive_quoting_and_parent_shell_survives_exit() {
    let literal = "quotes '\" $(echo BAD) `echo BAD` \\ unicode λ\n".repeat(150);
    let body = format!("printf '%s' '{}'\nexit 7", literal.replace('\'', "'\\''"));
    let command = script::command(&body, &["sh".into(), "-c".into()], "test", false);
    assert!(command.lines().all(|line| line.len() < 2048));
    let result = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "{}\nprintf 'parent-alive'",
            command.trim_end_matches('\r')
        ))
        .output()
        .unwrap();
    assert!(result.status.success());
    let stdout = String::from_utf8(result.stdout.clone()).unwrap();
    let mut output = script::Output::new("test");
    output.push(&result.stdout);
    assert!(String::from_utf8_lossy(output.after(0).unwrap()).starts_with(&literal));
    assert!(stdout.ends_with("parent-alive"));
    assert_eq!(output.result, Some(7));
}

#[cfg(unix)]
#[test]
fn clear_precedes_alternate_interpreter_without_changing_its_exit_status() {
    let command = script::command(
        "print('visible'); raise SystemExit(7)",
        &["python3".into(), "-c".into()],
        "clear",
        true,
    );
    let result = std::process::Command::new("sh")
        .arg("-c")
        .arg(command.trim_end_matches('\r'))
        .output()
        .unwrap();
    assert!(result.stdout.starts_with(b"\x1b[2J\x1b[H"));
    let mut output = script::Output::new("clear");
    output.push(&result.stdout);
    assert!(output.after(0).unwrap().starts_with(b"visible\n"));
    assert_eq!(output.result, Some(7));
    let command = script::command("printf visible", &["sh".into(), "-c".into()], "line", false);
    let result = std::process::Command::new("sh")
        .arg("-c")
        .arg(command.trim_end_matches('\r'))
        .output()
        .unwrap();
    let mut output = script::Output::new("line");
    output.push(&result.stdout);
    assert_eq!(output.after(0).unwrap(), b"visible\n");
    assert!(result.stdout.ends_with(b"\r\x1b[2K"));
}

#[test]
fn presentation_defaults_and_command_clear_overrides_are_explicit() {
    let config = Config::parse("version: 1\nname: demo\nsource: vm.yaml\ndefaults: {terminal_clear: true}\nsteps:\n  - terminal.open: {resource: {kind: vm, name: app}, as: shell}\n  - terminal.run: {terminal: shell, command: echo hello, clear: false}\n  - view.fit: {resources: [{kind: vm, name: app}, {kind: vm, name: worker}]}\n  - panel.close: properties").unwrap();
    assert!(config.presentation.fullscreen);
    assert_eq!(config.presentation.bottom_height, 0.42);
    assert!(config.defaults.terminal_clear);
    let Action::RunTerminal(command) = &config.steps[1].action else {
        panic!()
    };
    assert_eq!(command.clear, Some(false));
    for height in ["0", "1", ".nan"] {
        assert!(Config::parse(&format!("version: 1\nname: demo\nsource: vm.yaml\npresentation: {{bottom_height: {height}}}\nsteps: [{{view.fit: {{}}}}]")).is_err());
    }
}

#[derive(Default)]
struct MemoryArtifacts {
    report: std::sync::Arc<std::sync::Mutex<Option<Value>>>,
    ticks: std::sync::Arc<std::sync::Mutex<Vec<f64>>>,
    events: std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
}
impl Artifacts for MemoryArtifacts {
    fn tick(&mut self, _: &egui::Context, elapsed: f64) -> Result<()> {
        self.ticks.lock().unwrap().push(elapsed);
        Ok(())
    }
    fn ready(&self) -> bool {
        true
    }
    fn screenshot(&mut self, _: &str) -> Result<()> {
        Ok(())
    }
    fn screenshot_pending(&self) -> bool {
        false
    }
    fn event(&mut self, event: &Value) -> Result<()> {
        self.events.lock().unwrap().push(event.clone());
        Ok(())
    }
    fn finish(&mut self, report: Value) -> Result<()> {
        *self.report.lock().unwrap() = Some(report);
        Ok(())
    }
    fn finished(&mut self) -> Option<Result<()>> {
        self.report.lock().unwrap().is_some().then_some(Ok(()))
    }
}
struct Host {
    value: Value,
    edits: usize,
    ready: bool,
    selections: Vec<(
        Vec<vmctl_viz_core::ResourceId>,
        vmctl_viz_vis::automation::OtherNodes,
        bool,
    )>,
}
impl Controls for Host {
    fn resource(&self, _: &vmctl_viz_core::ResourceId) -> Option<Value> {
        Some(self.value.clone())
    }
    fn replace_resource(&mut self, _: &vmctl_viz_core::ResourceId, value: Value) -> Result<()> {
        self.edits += 1;
        self.value = value;
        Ok(())
    }
    fn resource_state(&self, _: &vmctl_viz_core::ResourceId) -> Option<String> {
        self.ready.then(|| "running".into())
    }
    fn focus(&mut self, _: &vmctl_viz_core::ResourceId) -> Result<()> {
        Ok(())
    }
    fn deselect(&mut self) {}
    fn select(
        &mut self,
        resources: &[vmctl_viz_core::ResourceId],
        others: vmctl_viz_vis::automation::OtherNodes,
        inverse: bool,
    ) -> Result<()> {
        self.selections.push((resources.to_vec(), others, inverse));
        Ok(())
    }
    fn fit(&mut self, _: &[vmctl_viz_core::ResourceId]) -> Result<()> {
        Ok(())
    }
    fn panel(&mut self, _: ToolPanel) {}
    fn panel_close(&mut self, _: ToolPanel) {}
    fn panel_maximize(&mut self, _: ToolPanel) {}
    fn panel_restore(&mut self) {}
    fn terminal_open(&mut self, _: &vmctl_viz_core::ResourceId) -> Result<Option<TerminalId>> {
        unreachable!()
    }
    fn terminal_ready(&self, _: TerminalId) -> Result<bool> {
        unreachable!()
    }
    fn terminal_focus(&mut self, _: TerminalId) -> Result<()> {
        unreachable!()
    }
    fn terminal_cursor(&self, _: TerminalId) -> Result<u64> {
        unreachable!()
    }
    fn terminal_output(&self, _: TerminalId, _: u64) -> Result<&[u8]> {
        unreachable!()
    }
    fn terminal_send(&mut self, _: TerminalId, _: &[u8]) -> Result<()> {
        unreachable!()
    }
    fn terminal_key(&mut self, _: TerminalId, _: egui::Key, _: egui::Modifiers) -> Result<()> {
        unreachable!()
    }
    fn terminal_close(&mut self, _: TerminalId) {
        unreachable!()
    }
    fn terminal_transcript(&self, _: TerminalId) -> String {
        unreachable!()
    }
    fn capture_start(&mut self) -> Result<bool> {
        unreachable!()
    }
    fn capture_stop(&mut self) {
        unreachable!()
    }
    fn capture_stopped(&self) -> Result<bool> {
        unreachable!()
    }
    fn capture_snapshot(&self) -> Result<Option<&vmctl_viz_api::NetworkSnapshot>> {
        unreachable!()
    }
    fn capture_filter(&mut self, _: &TrafficFilter) {
        unreachable!()
    }
    fn capture_color(&mut self, _: TrafficColor) {
        unreachable!()
    }
    fn capture_close(&mut self) {
        unreachable!()
    }
    fn cleanup_complete(&self) -> Result<bool> {
        Ok(true)
    }
}
fn frames(runner: &mut Runner, host: &mut Host, count: usize) {
    let ctx = egui::Context::default();
    for frame in 0..count {
        let mut output = ctx.run_ui(
            egui::RawInput {
                time: Some(frame as f64 * 0.1),
                ..Default::default()
            },
            |ui| runner.update(host, ui),
        );
        output.textures_delta.clear();
    }
}
#[test]
fn runner_applies_once_waits_for_observations_and_reports_timeouts() {
    let mut spec = config("  - property.set: {resource: {kind: vm, name: app}, path: /cpus, value: 4}\n  - timeout: 300ms\n    wait: {resource: {kind: vm, name: app}, state: running}").unwrap();
    spec.presentation.pacing = Pacing::Test;
    let artifacts = MemoryArtifacts::default();
    let report = artifacts.report.clone();
    let mut runner = Runner::new(spec, Box::new(artifacts), "test".into());
    let mut host = Host {
        value: json!({"cpus":1}),
        edits: 0,
        ready: false,
        selections: Vec::new(),
    };
    frames(&mut runner, &mut host, 30);
    assert_eq!(host.edits, 1);
    assert_eq!(host.value["cpus"], 4);
    assert!(runner.done);
    let report = report.lock().unwrap();
    assert_eq!(report.as_ref().unwrap()["status"], "failed");
    assert!(
        report.as_ref().unwrap()["error"]
            .as_str()
            .unwrap()
            .contains("Timed out")
    );
}
#[test]
fn stop_prevents_new_actions_and_still_finalizes_artifacts() {
    let artifacts = MemoryArtifacts::default();
    let report = artifacts.report.clone();
    let mut runner = Runner::new(
        config("  - property.set: {resource: {kind: vm, name: app}, path: /cpus, value: 4}")
            .unwrap(),
        Box::new(artifacts),
        "stop".into(),
    );
    let mut host = Host {
        value: json!({"cpus":1}),
        edits: 0,
        ready: true,
        selections: Vec::new(),
    };
    runner.stop();
    frames(&mut runner, &mut host, 10);
    assert_eq!(host.edits, 0);
    assert_eq!(report.lock().unwrap().as_ref().unwrap()["error"], "Stopped");
    assert!(runner.done);
}

struct Demo {
    runner: Runner,
    host: Host,
    ctx: egui::Context,
    now: f64,
    labels: BTreeMap<String, egui::Pos2>,
}
impl Demo {
    fn new(spec: Config) -> Self {
        Self {
            runner: Runner::new(spec, Box::new(MemoryArtifacts::default()), "demo".into()),
            host: Host {
                value: json!({"cpus":1}),
                edits: 0,
                ready: false,
                selections: Vec::new(),
            },
            ctx: egui::Context::default(),
            now: 0.,
            labels: BTreeMap::new(),
        }
    }
    fn frame(&mut self, seconds: f64, events: Vec<egui::Event>) {
        self.now += seconds;
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                time: Some(self.now),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100., 800.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                self.runner.tick(&mut self.host, ui);
                egui::Panel::bottom("footer").show(ui, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        self.runner.controls(ui);
                    });
                });
                if ui.ctx().current_pass_index() == 0 {
                    ui.ctx().request_discard("test layout retry");
                }
            },
        );
        fn labels(shape: &egui::Shape, found: &mut BTreeMap<String, egui::Pos2>) {
            match shape {
                egui::Shape::Text(t) => {
                    found.insert(
                        t.galley.text().into(),
                        t.galley.rect.translate(t.pos.to_vec2()).center(),
                    );
                }
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        labels(shape, found);
                    }
                }
                _ => {}
            }
        }
        self.labels.clear();
        for shape in output.shapes {
            labels(&shape.shape, &mut self.labels);
        }
        output.textures_delta.clear();
    }
    fn tick(&mut self, seconds: f64) {
        self.frame(seconds, vec![]);
    }
    fn click(&mut self, label: &str) {
        // Use actual egui hit testing, including disabled controls and the menu.
        for _ in 0..3 {
            self.tick(0.001);
        }
        let pos = self.labels[label];
        self.frame(0.001, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(
                0.001,
                vec![egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
    }
}
const EDITS: &str = "  - id: first\n    property.set: {resource: {kind: vm, name: app}, path: /cpus, value: 2}\n  - id: second\n    property.set: {resource: {kind: vm, name: app}, path: /cpus, value: 3}";

#[test]
fn runner_passes_inverse_selection_and_defaults_once() {
    use vmctl_viz_vis::automation::OtherNodes;
    let mut demo = Demo::new(config("  - view.select: {resources: [{kind: vm, name: app}], others: hide, inverse: true}\n  - view.select: {resources: [{kind: network, name: lan}]}\n  - hold: 1s").unwrap());
    for _ in 0..12 {
        demo.tick(0.2);
    }
    assert_eq!(
        demo.host.selections,
        vec![
            (
                vec![vmctl_viz_core::ResourceId::new(
                    vmctl_viz_core::ResourceKind::Vm,
                    "app"
                )],
                OtherNodes::Hide,
                true
            ),
            (
                vec![vmctl_viz_core::ResourceId::new(
                    vmctl_viz_core::ResourceKind::Network,
                    "lan"
                )],
                OtherNodes::Dim,
                false
            ),
        ]
    );
}

#[test]
fn next_runs_one_step_and_keeps_the_last_step_open_for_inspection() {
    let mut spec = config(EDITS).unwrap();
    spec.presentation.start_paused = true;
    let mut demo = Demo::new(spec);
    demo.tick(0.);
    demo.tick(120.);
    assert_eq!(demo.host.edits, 0);
    assert_eq!(demo.runner.progress(), "Ready 0/2");
    demo.click("Next");
    demo.tick(0.1);
    demo.tick(120.);
    assert_eq!(demo.host.value["cpus"], 2);
    assert_eq!(demo.host.edits, 1);
    assert_eq!(demo.runner.progress(), "Paused after 1/2");
    assert!(demo.labels.contains_key("first · property.set"));
    assert!(demo.labels["Next"].x > 800. && demo.labels["Next"].y > 750.);
    demo.click("Next");
    demo.tick(0.1);
    demo.tick(120.);
    assert_eq!(demo.host.edits, 2);
    assert_eq!(demo.runner.progress(), "Paused after 2/2");
    assert!(!demo.runner.done);
    demo.click("Next"); // Disabled at the end.
    assert!(!demo.runner.done);
    demo.click("Continue");
    demo.tick(0.1);
    assert!(demo.runner.done);
    assert!(demo.runner.failure.is_none());
}

#[test]
fn continue_honors_breaks_and_run_to_end_skips_them() {
    let mut spec = Config::parse(&format!(
        "version: 1\nname: check\nsource: vm.yaml\npresentation: {{start_paused: true, pacing: test}}\nsteps:\n{}",
        EDITS.replace("    property.set", "    break: true\n    property.set")
    )).unwrap();
    assert!(spec.steps.iter().all(|s| s.breakpoint));
    let mut demo = Demo::new(spec.clone());
    demo.tick(0.);
    demo.click("Continue");
    demo.tick(0.1);
    demo.tick(120.);
    assert_eq!(demo.host.edits, 1);
    assert_eq!(demo.runner.progress(), "Paused after 1/2");
    demo.click("Continue");
    demo.tick(0.1);
    demo.tick(120.);
    assert_eq!(demo.runner.progress(), "Paused after 2/2");

    // The dropdown also bypasses a breakpoint on the final action.
    spec.presentation.pacing = Pacing::Demo;
    let mut demo = Demo::new(spec);
    demo.tick(0.);
    demo.click("...");
    demo.click("Run to end");
    for _ in 0..10 {
        demo.tick(0.1);
    }
    assert_eq!(demo.host.edits, 2);
    assert!(demo.runner.done);
    assert!(demo.runner.failure.is_none());
}

#[test]
fn break_freezes_the_remaining_timeout_and_next_waits_for_completion() {
    let spec = config("  - timeout: 1s\n    wait: {resource: {kind: vm, name: app}, state: running}\n  - property.set: {resource: {kind: vm, name: app}, path: /cpus, value: 4}").unwrap();
    let mut demo = Demo::new(spec.clone());
    demo.tick(0.);
    demo.tick(0.3);
    demo.click("Break");
    demo.tick(120.);
    assert_eq!(demo.runner.progress(), "Paused at 1/2");
    assert!(demo.runner.failure.is_none());
    demo.click("Next");
    demo.tick(0.2);
    assert_eq!(demo.runner.progress(), "Running 1/2");
    assert_eq!(demo.host.edits, 0);
    demo.host.ready = true;
    demo.tick(0.1);
    demo.tick(120.);
    assert_eq!(demo.runner.progress(), "Paused after 1/2");
    assert!(demo.runner.failure.is_none());
    assert_eq!(demo.host.edits, 0);

    let mut demo = Demo::new(spec);
    demo.tick(0.);
    demo.tick(0.3);
    demo.click("Break");
    demo.tick(120.);
    demo.click("Continue");
    demo.tick(0.5);
    assert!(demo.runner.failure.is_none());
    demo.tick(0.3);
    assert!(demo.runner.failure.as_ref().unwrap().contains("Timed out"));
}

#[test]
fn hold_pauses_its_timer_but_keeps_recording_wall_time() {
    let spec = config("  - hold: 1s").unwrap();
    let artifacts = MemoryArtifacts::default();
    let ticks = artifacts.ticks.clone();
    let events = artifacts.events.clone();
    let report = artifacts.report.clone();
    let mut demo = Demo::new(spec);
    demo.runner.artifacts = Box::new(artifacts);
    demo.tick(0.);
    demo.tick(0.3);
    demo.click("Break");
    demo.tick(120.);
    assert!(ticks.lock().unwrap().last().unwrap() > &120.);
    demo.click("Next");
    demo.tick(0.5);
    assert_eq!(demo.runner.index, 0);
    demo.tick(0.3);
    assert_eq!(demo.runner.progress(), "Paused after 1/1");
    demo.click("Continue");
    demo.tick(0.1);
    assert!(demo.runner.done);
    let report = report.lock().unwrap();
    let report = report.as_ref().unwrap();
    assert_eq!(report["status"], "passed");
    assert!(report["duration_seconds"].as_f64().unwrap() > 121.);
    assert_eq!(
        events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e["event"] == "playback_changed" && e["mode"] == "paused")
            .count(),
        2
    );
}

#[test]
fn hold_countdown_is_visible_and_freezes_during_manual_pause() {
    let mut demo = Demo::new(
        config("  - chapter: {title: NFS isolation, subtitle: VNI 3 / VNI 8}\n  - hold: 5s")
            .unwrap(),
    );
    demo.tick(0.);
    demo.tick(0.3);
    assert!(demo.labels.contains_key("hold 5s"));
    demo.tick(1.1);
    assert!(demo.labels.contains_key("hold 4s"));
    demo.click("Break");
    demo.tick(120.);
    assert!(demo.labels.contains_key("hold 4s"));
    demo.click("Next");
    demo.tick(1.);
    assert!(demo.labels.contains_key("hold 3s"));
    demo.tick(3.);
    assert!(demo.labels.contains_key("hold 0s"));
    assert_eq!(demo.runner.progress(), "Paused after 2/2");
}

#[test]
fn stop_while_paused_finalizes_without_executing_more_actions() {
    let mut spec = config(EDITS).unwrap();
    spec.presentation.start_paused = true;
    let mut demo = Demo::new(spec);
    demo.tick(0.);
    demo.click("Next");
    demo.tick(0.1);
    demo.click("...");
    demo.click("Stop");
    demo.tick(0.1);
    assert!(demo.runner.done);
    assert_eq!(demo.host.edits, 1);
    assert_eq!(demo.runner.failure.as_deref(), Some("Stopped"));
}

#[test]
fn test_pacing_skips_timed_holds_but_next_still_stops_after_one_step() {
    let mut spec = config("  - hold: 2m\n  - hold: 5s\n  - view.fit: {}").unwrap();
    spec.presentation.start_paused = true;
    spec.presentation.pacing = Pacing::Test;
    let mut demo = Demo::new(spec);
    demo.tick(0.);
    demo.click("Next");
    demo.tick(0.1);
    assert_eq!(demo.runner.progress(), "Paused after 1/3");
    demo.click("Continue");
    for _ in 0..5 {
        demo.tick(0.1);
    }
    assert!(demo.runner.done);
    assert!(demo.runner.failure.is_none());
}
