// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn long_video_finalization_survives_old_watchdog_but_remains_bounded() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(
        temp.path().join("vm.yaml"),
        "version: '0.6'\nname: lab\nvms: {}\n",
    )
    .unwrap();
    let config = temp.path().join("scenario.yaml");
    fs::write(&config, "version: 1\nname: export\nsource: vm.yaml\nrecording:\n  enabled: false\nsteps:\n  - hold: 1s\n").unwrap();
    let launch = Launch::load(&config, temp.path().join("missing-ffmpeg")).unwrap();
    let mut artifacts = NativeArtifacts::new(&launch).unwrap();
    // Hold the worker reply pending without starting an encoder or sleeping.
    artifacts.tx = None;
    let (_replies, rx) = mpsc::channel();
    artifacts.rx = rx;
    artifacts.elapsed = 600.;
    artifacts.finish(json!({"status": "passed"})).unwrap();
    let ctx = egui::Context::default();
    artifacts.finish_started = Some(Instant::now() - Duration::from_secs(121));
    artifacts.tick(&ctx, 721.).unwrap();
    assert!(artifacts.worker_result.is_none());
    assert!(artifacts.error.is_none());
    artifacts.finish_started =
        Some(Instant::now() - annotations::encode_timeout(600.) - Duration::from_secs(31));
    artifacts.tick(&ctx, 1831.).unwrap();
    assert!(matches!(artifacts.worker_result, Some(Err(_))));
    assert_eq!(
        artifacts.error.as_deref(),
        Some("Video finalization timed out")
    );
}

#[test]
fn demo_live_preset_opens_paused_and_resizable_without_recording() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("vm.yaml");
    fs::write(&source, "version: '0.6'\nname: demo-check\nvms: {}\n").unwrap();
    let builder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/scenarios/fabric-demo/build.py");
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
    let recording =
        Config::parse(&fs::read_to_string(output.join("scenario.yaml")).unwrap()).unwrap();
    assert!(recording.recording.enabled);
    let selections = recording
        .steps
        .iter()
        .filter_map(|step| match &step.action {
            Action::Select(selection) => Some(selection),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(!selections.is_empty());
    assert!(selections.iter().all(|selection| !selection.inverse));
    assert!(recording.presentation.fullscreen);
    assert_eq!(recording.presentation.viewport, [2560, 1440]);
    let launch = Launch::load(
        &output.join("live.yaml"),
        temp.path().join("missing-ffmpeg"),
    )
    .unwrap();
    assert!(launch.config.presentation.start_paused);
    assert!(!launch.config.recording.enabled);
    let options = launch.into_options().unwrap();
    assert!(options.resizable);
    assert!(!options.fullscreen);
    assert_eq!(options.viewport, [1500, 960]);

    // The same windowed scenario must lock its dimensions if recording is enabled.
    let mut launch = Launch::load(
        &output.join("live.yaml"),
        temp.path().join("missing-ffmpeg"),
    )
    .unwrap();
    launch.config.recording.enabled = true;
    assert!(!launch.into_options().unwrap().resizable);
}

#[test]
fn focus_set_example_covers_both_modes_and_inversion_with_valid_resources() {
    use vmctl_viz_vis::automation::OtherNodes;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/scenarios");
    let config = Config::parse(&fs::read_to_string(root.join("focus-set.yaml")).unwrap()).unwrap();
    let document = Document::load(&root.join(&config.source)).unwrap();
    let modes = config
        .steps
        .iter()
        .filter_map(|step| {
            if let Action::Select(selection) = &step.action {
                for resource in &selection.resources {
                    assert!(document.resource(&resource.id()).is_some());
                }
                Some((selection.others, selection.inverse))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(
        modes,
        vec![
            (OtherNodes::Dim, false),
            (OtherNodes::Hide, false),
            (OtherNodes::Dim, true),
            (OtherNodes::Hide, true)
        ]
    );
}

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
