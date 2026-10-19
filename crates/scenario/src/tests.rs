use super::*;

fn config(steps: &str) -> Result<Config> {
    Config::parse(&format!(
        "version: 1\nname: check\nsource: vm.yaml\nsteps:\n{steps}"
    ))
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
    ] {
        assert!(super::tests::config(steps).is_err(), "accepted {steps}");
    }
    assert!(super::tests::config("  - terminal.open: {resource: {kind: vm, name: app}, as: s}\n  - terminal.run: {terminal: s, command: hi, script: hi}").is_err());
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
    let command = script::command("exit 7", &["sh".into(), "-c".into()], "one");
    assert_eq!(script::exit_status(command.as_bytes(), "one"), None);
    assert_eq!(
        script::exit_status(b"\x1etwo:0\x1f\r\n\x1eone:7\x1f", "one"),
        Some(7)
    );
    assert_eq!(script::exit_status(b"\x1eone:7", "one"), None);
}
#[cfg(unix)]
#[test]
fn arbitrary_script_arguments_survive_quoting_and_parent_shell_survives_exit() {
    let literal = "quotes '\" $(echo BAD) `echo BAD` \\ unicode λ\n".repeat(150);
    let body = format!("printf '%s' '{}'\nexit 7", literal.replace('\'', "'\\''"));
    let command = script::command(&body, &["sh".into(), "-c".into()], "test");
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
    assert!(stdout.starts_with(&literal));
    assert!(stdout.ends_with("parent-alive"));
    assert_eq!(script::exit_status(&result.stdout, "test"), Some(7));
}

#[derive(Default)]
struct MemoryArtifacts {
    report: std::sync::Arc<std::sync::Mutex<Option<Value>>>,
}
impl Artifacts for MemoryArtifacts {
    fn tick(&mut self, _: &egui::Context, _: f64) -> Result<()> {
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
    fn event(&mut self, _: &Value) -> Result<()> {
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
    fn fit(&mut self) {}
    fn panel(&mut self, _: ToolPanel) {}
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
    };
    runner.stop();
    frames(&mut runner, &mut host, 10);
    assert_eq!(host.edits, 0);
    assert_eq!(report.lock().unwrap().as_ref().unwrap()["error"], "Stopped");
    assert!(runner.done);
}
