use super::*;

#[cfg(unix)]
#[test]
fn every_generated_fabric_variant_loads_scripts_slides_and_chapters() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("vm.yaml");
    fs::write(&source, "version: '0.6'\nname: fabric-check\nvms: {}\n").unwrap();
    let builder =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/scenarios/fabric/build.py");
    let output = temp.path().join("generated");
    let result = Command::new("python3")
        .arg(builder)
        .arg("--source")
        .arg(&source)
        .arg("--output")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    for (name, paused, test) in [
        ("scenario.yaml", false, false),
        ("live.yaml", true, false),
        ("check.yaml", false, true),
    ] {
        let path = output.join(name);
        let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let original = Config::parse(&value.to_string()).unwrap();
        assert_eq!(original.presentation.start_paused, paused);
        assert_eq!(
            original.presentation.pacing == crate::config::Pacing::Test,
            test
        );
        assert_eq!(original.recording.enabled, !test);
        // Asset preparation is identical without an encoder or any live operations.
        value["recording"]["enabled"] = json!(false);
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        let launch = Launch::load(&path, temp.path().join("missing-ffmpeg")).unwrap();
        let mut chapters = 0;
        let mut slides = 0;
        for step in &launch.config.steps {
            match &step.action {
                Action::Chapter(chapter) => {
                    assert!(
                        launch
                            .directory
                            .join(chapter.prepared_image.as_ref().unwrap())
                            .is_file()
                    );
                    chapters += 1;
                }
                Action::Slide(slide) => {
                    assert!(
                        launch
                            .directory
                            .join(slide.prepared_image.as_ref().unwrap())
                            .is_file()
                    );
                    slides += 1;
                }
                Action::RunTerminal(run) => {
                    assert!(run.file.is_none());
                    assert!(run.script.as_ref().or(run.command.as_ref()).is_some());
                }
                Action::ExpectNetwork(expect) => assert!(expect.since.is_some()),
                Action::ExpectTerminal(expect) => assert!(matches!(
                    expect.source,
                    Some(crate::config::TerminalExpectSource::Command)
                )),
                _ => {}
            }
        }
        assert_eq!(chapters, 5);
        assert_eq!(slides, 2);
    }
}
