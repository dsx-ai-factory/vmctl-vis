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
fn live_scenario_opens_paused_and_resizable_without_recording() {
    let temp = tempfile::tempdir().unwrap();
    let path = write_launch_fixture(temp.path());
    let launch = Launch::load(&path, temp.path().join("missing-ffmpeg")).unwrap();
    assert!(launch.config.presentation.start_paused);
    assert!(!launch.config.recording.enabled);
    let options = launch.into_options().unwrap();
    assert!(options.resizable);
    assert!(!options.fullscreen);
    assert_eq!(options.viewport, [1500, 960]);

    // The same windowed scenario must lock its dimensions if recording is enabled.
    let mut launch = Launch::load(&path, temp.path().join("missing-ffmpeg")).unwrap();
    launch.config.recording.enabled = true;
    assert!(!launch.into_options().unwrap().resizable);

    let mut launch = Launch::load(&path, temp.path().join("missing-ffmpeg")).unwrap();
    launch.config.recording.enabled = true;
    launch.config.presentation.fullscreen = true;
    launch.config.presentation.viewport = [2560, 1440];
    let options = launch.into_options().unwrap();
    assert!(!options.resizable);
    assert!(options.fullscreen);
    assert_eq!(options.viewport, [2560, 1440]);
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
fn scenario_pacing_variants_load_scripts_slides_and_chapters() {
    let temp = tempfile::tempdir().unwrap();
    let path = write_launch_fixture(temp.path());
    let mut value: Value = serde_yaml_ng::from_slice(&fs::read(&path).unwrap()).unwrap();
    for (paused, pacing) in [(false, "demo"), (true, "demo"), (false, "test")] {
        value["presentation"]["start_paused"] = json!(paused);
        value["presentation"]["pacing"] = json!(pacing);
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        let launch = Launch::load(&path, temp.path().join("missing-ffmpeg")).unwrap();
        assert_eq!(launch.config.presentation.start_paused, paused);
        assert_eq!(
            launch.config.presentation.pacing == crate::config::Pacing::Test,
            pacing == "test"
        );
        let mut chapters = 0;
        let mut slides = 0;
        let mut scripts = 0;
        for (index, step) in launch.config.steps.iter().enumerate() {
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
                    let expected = include_str!("../../testdata/launch/workload.py");
                    assert_eq!(run.script.as_deref(), Some(expected));
                    assert_eq!(
                        fs::read_to_string(
                            launch
                                .directory
                                .join(format!("scripts/step-{}.txt", index + 1))
                        )
                        .unwrap(),
                        expected
                    );
                    scripts += 1;
                }
                Action::ExpectNetwork(expect) => assert!(expect.since.is_some()),
                Action::ExpectTerminal(expect) => assert!(matches!(
                    expect.source,
                    Some(crate::config::TerminalExpectSource::Command)
                )),
                _ => {}
            }
        }
        assert_eq!(chapters, 2);
        assert_eq!(slides, 2);
        assert_eq!(scripts, 1);
    }
}

fn write_launch_fixture(directory: &Path) -> PathBuf {
    for (name, contents) in [
        ("vm.yaml", include_str!("../../testdata/launch/vm.yaml")),
        (
            "scenario.yaml",
            include_str!("../../testdata/launch/scenario.yaml"),
        ),
        (
            "workload.py",
            include_str!("../../testdata/launch/workload.py"),
        ),
    ] {
        fs::write(directory.join(name), contents).unwrap();
    }
    directory.join("scenario.yaml")
}
