// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Desktop startup, bounded frame delivery, and FFmpeg encoding.
mod annotations;
mod slides;
#[cfg(all(test, unix))]
mod tests;
mod x11;
use super::{
    Artifacts, Runner,
    config::{Action, Config},
};
use annotations::Annotation;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, VecDeque},
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use vmctl_viz_core::Document;

pub type Outcome = Arc<Mutex<Option<std::result::Result<(), String>>>>;
pub struct Launch {
    pub(crate) config: Config,
    pub(crate) document: Option<Document>,
    directory: PathBuf,
    nonce: String,
    ffmpeg: PathBuf,
    pub(crate) outcome: Outcome,
}
impl Launch {
    pub fn load(path: &Path, ffmpeg: PathBuf) -> Result<Self> {
        let path = path.canonicalize().context("cannot open scenario file")?;
        let base = path.parent().unwrap();
        let yaml = fs::read_to_string(&path)?;
        ensure!(yaml.len() <= 2 * 1024 * 1024, "scenario file exceeds 2 MiB");
        let mut config =
            Config::parse(&yaml).with_context(|| format!("invalid scenario {}", path.display()))?;
        let document = Document::load(&base.join(&config.source))?;
        let mut scripts = Vec::new();
        for (i, step) in config.steps.iter_mut().enumerate() {
            if let Action::RunTerminal(run) = &mut step.action {
                if let Some(file) = run.file.take() {
                    run.script = Some(
                        fs::read_to_string(base.join(&file))
                            .with_context(|| format!("cannot read script {file}"))?,
                    );
                }
                scripts.push((
                    i + 1,
                    run.command
                        .as_ref()
                        .or(run.script.as_ref())
                        .unwrap()
                        .clone(),
                ));
            }
        }
        config.validate()?;
        if config.recording.enabled {
            let output = Command::new(&ffmpeg)
                .args(["-version"])
                .output()
                .with_context(|| {
                    format!(
                        "cannot run {}; install FFmpeg or use --scenario-ffmpeg",
                        ffmpeg.display()
                    )
                })?;
            ensure!(output.status.success(), "FFmpeg preflight failed");
        }
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_micros();
        let nonce = format!("{timestamp}-{}", std::process::id());
        let output = base.join(&config.recording.output);
        fs::create_dir_all(&output)?;
        let directory = output.join(&nonce);
        fs::create_dir(&directory)?;
        fs::create_dir(directory.join("screenshots"))?;
        fs::create_dir(directory.join("scripts"))?;
        fs::write(directory.join("scenario.yaml"), yaml)?;
        fs::write(
            directory.join("source.yaml"),
            fs::read(document.source.as_ref().unwrap())?,
        )?;
        for (index, step) in config.steps.iter_mut().enumerate() {
            if let Action::Chapter(chapter) = &mut step.action {
                chapter.prepared_image = Some(
                    annotations::prepare(
                        chapter,
                        &directory,
                        config.presentation.viewport,
                        index + 1,
                    )
                    .with_context(|| format!("cannot prepare chapter at step {}", index + 1))?,
                );
            }
            if let Action::Slide(slide) = &mut step.action {
                slide.prepared_image = Some(
                    slides::prepare(
                        slide,
                        base,
                        &directory,
                        config.presentation.viewport,
                        index + 1,
                    )
                    .with_context(|| format!("cannot prepare slide at step {}", index + 1))?,
                );
            }
        }
        for (i, script) in scripts {
            fs::write(
                directory.join("scripts").join(format!("step-{i}.txt")),
                script,
            )?;
        }
        fs::write(
            directory.join("result.json"),
            serde_json::to_vec_pretty(&json!({"version":1,"name":config.name,"status":"running"}))?,
        )?;
        println!("Scenario artifacts: {}", directory.display());
        Ok(Self {
            config,
            document: Some(document),
            directory,
            nonce,
            ffmpeg,
            outcome: Arc::new(Mutex::new(None)),
        })
    }
    pub fn take_document(&mut self) -> Document {
        self.document
            .take()
            .expect("scenario document already taken")
    }
    /// Keep the local source snapshot in the run artifacts, but identify the
    /// document with the exact path registered on the connected backend. This
    /// performs no filesystem access or registration on either host.
    pub fn set_backend_source(&mut self, source: PathBuf) -> Result<()> {
        ensure!(
            source.is_absolute(),
            "backend source must be an absolute path"
        );
        let parent = source.parent().context("backend source must name a file")?;
        let document = self
            .document
            .as_mut()
            .context("scenario document already taken")?;
        document.base = parent.into();
        self.config.source = source.to_string_lossy().into_owned();
        document.source = Some(source);
        Ok(())
    }
    pub fn outcome(&self) -> Outcome {
        self.outcome.clone()
    }
    pub fn into_options(self) -> Result<vmctl_viz_vis::automation::Options> {
        let viewport = self.config.presentation.viewport;
        let theme = match self.config.presentation.theme {
            super::config::Theme::Dark => egui::Theme::Dark,
            super::config::Theme::Light => egui::Theme::Light,
        };
        Ok(vmctl_viz_vis::automation::Options {
            viewport,
            fullscreen: self.config.presentation.fullscreen,
            resizable: !self.config.recording.enabled,
            bottom_height: self.config.presentation.bottom_height,
            scale: self.config.presentation.scale,
            theme,
            driver: Box::new(self.runner()?),
        })
    }
    pub(crate) fn runner(self) -> Result<Runner> {
        let artifacts = NativeArtifacts::new(&self)?;
        Ok(Runner::new(self.config, Box::new(artifacts), self.nonce))
    }
}

#[derive(Clone)]
struct CaptureTag {
    time: f64,
    names: Vec<String>,
}
struct Frame {
    image: Arc<egui::ColorImage>,
    time: f64,
    names: Vec<String>,
    origin_epoch: f64,
    recording: bool,
}
enum Work {
    Frame(Frame),
    Freeze,
    Finish(f64, Vec<Annotation>),
}
enum Reply {
    Frame { names: Vec<String>, recording: bool },
    RecordingReady,
    Frozen,
    Finished(Result<Value, String>),
}
struct NativeArtifacts {
    directory: PathBuf,
    outcome: Outcome,
    events: BufWriter<File>,
    tx: Option<SyncSender<Work>>,
    rx: Receiver<Reply>,
    process: Arc<Mutex<Option<Child>>>,
    fps: u32,
    video: bool,
    fullscreen: bool,
    viewport_checked: bool,
    presentation: Value,
    next_capture: f64,
    frozen: bool,
    freeze_sent: bool,
    continuous: bool,
    recording_started: bool,
    rendered_frames: u64,
    in_flight: VecDeque<f64>,
    requested: Vec<String>,
    pending: BTreeSet<String>,
    ready: bool,
    dropped: u64,
    error: Option<String>,
    report: Option<Value>,
    finish_time: Option<f64>,
    finish_started: Option<Instant>,
    worker_result: Option<Result<Value, String>>,
    complete: bool,
    elapsed: f64,
    annotations: Vec<Annotation>,
}
impl NativeArtifacts {
    fn new(launch: &Launch) -> Result<Self> {
        let events = BufWriter::new(File::create(launch.directory.join("events.jsonl"))?);
        let (tx, work) = mpsc::sync_channel(3);
        let (replies, rx) = mpsc::channel();
        let directory = launch.directory.clone();
        let ffmpeg = launch.ffmpeg.clone();
        let fps = launch.config.recording.fps;
        let size = launch.config.presentation.viewport;
        let video = launch.config.recording.enabled;
        let capture_fps = launch.config.recording.capture_fps;
        let continuous = video && std::env::var_os("VMCTL_VIZ_HEADLESS_CHILD").is_some();
        let process = Arc::new(Mutex::new(None));
        let worker_process = process.clone();
        thread::Builder::new()
            .name("scenario-recorder".into())
            .spawn(move || {
                let result = encode(
                    work,
                    &replies,
                    &directory,
                    &ffmpeg,
                    fps,
                    capture_fps,
                    continuous,
                    size,
                    video,
                    worker_process,
                );
                let _ = replies.send(Reply::Finished(result.map_err(|e| format!("{e:#}"))));
            })?;
        Ok(Self {
            directory: launch.directory.clone(),
            outcome: launch.outcome.clone(),
            events,
            tx: Some(tx),
            rx,
            process,
            fps,
            video,
            fullscreen: launch.config.presentation.fullscreen,
            viewport_checked: false,
            presentation: Value::Null,
            next_capture: 0.,
            frozen: false,
            freeze_sent: false,
            continuous,
            recording_started: launch.config.recording.auto_start,
            rendered_frames: 0,
            in_flight: VecDeque::new(),
            requested: vec![],
            pending: BTreeSet::new(),
            ready: false,
            dropped: 0,
            error: None,
            report: None,
            finish_time: None,
            finish_started: None,
            worker_result: None,
            complete: false,
            elapsed: 0.,
            annotations: Vec::new(),
        })
    }
    fn drain(&mut self) {
        while let Ok(reply) = self.rx.try_recv() {
            match reply {
                Reply::Frame { names, recording } => {
                    self.ready |= !self.recording_started || (recording && !self.continuous);
                    for name in names {
                        self.pending.remove(&name);
                    }
                }
                Reply::RecordingReady => self.ready = true,
                Reply::Frozen => {
                    self.frozen = true;
                }
                Reply::Finished(result) => {
                    if let Err(error) = &result {
                        self.error = Some(error.clone());
                    }
                    self.worker_result = Some(result);
                }
            }
        }
    }
    fn finish_worker(&mut self) {
        let Some(time) = self.finish_time else {
            return;
        };
        if let Some(tx) = &self.tx {
            match tx.try_send(Work::Finish(time, self.annotations.clone())) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => {
                    self.tx = None;
                }
                Err(TrySendError::Full(_)) => {}
            }
        }
    }
    fn write_result(&mut self) -> Result<()> {
        let mut report = self.report.take().unwrap();
        if let Some(error) = &self.error {
            report["status"] = json!("failed");
            report["recording_error"] = json!(error);
        }
        report["recording"] = match &self.worker_result {
            Some(Ok(stats)) => stats.clone(),
            _ => json!({"enabled":self.video}),
        };
        report["recording"]["rendered_frames"] = json!(self.rendered_frames);
        if let Some(duration) = report["recording"]["duration_seconds"].as_f64() {
            report["recording"]["rendered_fps"] = json!(self.rendered_frames as f64 / duration);
        }
        report["recording"]["queue_dropped_frames"] = json!(self.dropped);
        report["presentation"] = self.presentation.clone();
        let successful = report["status"] == "passed";
        self.event(
            &json!({"event":"run_finished", "time":self.elapsed, "status":report["status"]}),
        )?;
        self.events.flush()?;
        let temporary = self.directory.join("result.json.tmp");
        fs::write(&temporary, serde_json::to_vec_pretty(&report)?)?;
        fs::rename(temporary, self.directory.join("result.json"))?;
        *self.outcome.lock().unwrap() = Some(if successful {
            Ok(())
        } else {
            Err(self
                .error
                .clone()
                .or_else(|| report["error"].as_str().map(str::to_owned))
                .unwrap_or_else(|| "Scenario failed".into()))
        });
        self.complete = true;
        Ok(())
    }
}
impl Artifacts for NativeArtifacts {
    fn tick(&mut self, ctx: &egui::Context, elapsed: f64) -> Result<()> {
        self.elapsed = elapsed;
        self.drain();
        if self.continuous && self.recording_started && !self.frozen {
            self.rendered_frames += 1;
            if self.ready
                && !self.freeze_sent
                && let Some(child) = self.process.lock().unwrap().as_mut()
                && let Some(status) = child.try_wait()?
            {
                bail!("Display capture exited early ({status}); see encoder.log");
            }
            // Keep the actual graph moving independently of evidence snapshots.
            ctx.request_repaint();
        }
        if self.report.is_some() {
            self.finish_worker();
            // The outer watchdog must allow the annotation worker's full budget,
            // plus time to flush the capture. Scenario elapsed time bounds the
            // video duration even when recording starts after preparation.
            let timeout = annotations::encode_timeout(self.finish_time.unwrap_or(self.elapsed))
                + Duration::from_secs(30);
            if self.worker_result.is_none()
                && self.finish_started.is_some_and(|t| t.elapsed() > timeout)
            {
                if let Some(child) = self.process.lock().unwrap().as_mut() {
                    let _ = child.kill();
                }
                self.error = Some("Video finalization timed out".into());
                self.worker_result = Some(Err(self.error.clone().unwrap()));
            }
            return Ok(());
        }
        if let Some(error) = &self.error {
            bail!("{error}");
        }
        if !self.viewport_checked {
            let (fullscreen, monitor) =
                ctx.input(|i| (i.viewport().fullscreen, i.viewport().monitor_size));
            let size = ctx.viewport_rect().size();
            if self.fullscreen
                && (fullscreen != Some(true)
                    || monitor.is_some_and(|monitor| (monitor - size).length() > 2.))
            {
                if elapsed > 10. {
                    self.viewport_checked = true;
                    bail!("Fullscreen window did not reach the display size");
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                ctx.request_repaint();
                return Ok(());
            }
            self.viewport_checked = true;
            if std::env::var_os("VMCTL_VIZ_HEADLESS_CHILD").is_some() {
                // Xvfb initially parks its pointer over the graph. Keep the
                // private pointer away from resources and hover affordances.
                ctx.send_viewport_cmd(egui::ViewportCommand::CursorPosition(egui::pos2(
                    size.x / 2.,
                    2.,
                )));
            }
            self.presentation = json!({"fullscreen": fullscreen, "window_points": [size.x, size.y],
                "monitor_points": monitor.map(|size| [size.x, size.y]), "pixels_per_point": ctx.pixels_per_point(),
                "headless": std::env::var_os("VMCTL_VIZ_HEADLESS_CHILD").is_some()});
        }
        let frames: Vec<_> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|event| {
                    if let egui::Event::Screenshot {
                        image, user_data, ..
                    } = event
                        && let Some(tag) = user_data
                            .data
                            .as_ref()
                            .and_then(|d| d.downcast_ref::<CaptureTag>())
                    {
                        return Some(Frame {
                            image: image.clone(),
                            time: tag.time,
                            names: tag.names.clone(),
                            recording: self.recording_started,
                            origin_epoch: SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_secs_f64()
                                - elapsed,
                        });
                    }
                    None
                })
                .collect()
        });
        for frame in frames {
            self.in_flight.retain(|time| *time != frame.time);
            if self.frozen && frame.names.is_empty() {
                continue;
            }
            let Some(tx) = &self.tx else {
                continue;
            };
            match tx.try_send(Work::Frame(frame)) {
                Ok(()) => {}
                Err(TrySendError::Full(Work::Frame(frame))) => {
                    self.dropped += 1;
                    self.requested.extend(frame.names);
                }
                Err(TrySendError::Disconnected(_)) => bail!("video encoder stopped"),
                Err(TrySendError::Full(_)) => unreachable!(),
            }
        }
        if self
            .in_flight
            .front()
            .is_some_and(|time| elapsed - time > 10.)
        {
            bail!("frame capture timed out");
        }
        if !self.frozen
            && self.in_flight.len() < 3
            && elapsed >= self.next_capture
            && ((self.video && self.recording_started && !self.continuous)
                || !self.ready
                || !self.requested.is_empty())
        {
            self.in_flight.push_back(elapsed);
            self.next_capture = elapsed + 1. / f64::from(self.fps);
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(
                CaptureTag {
                    time: elapsed,
                    names: std::mem::take(&mut self.requested),
                },
            )));
        }
        Ok(())
    }
    fn annotate(&mut self, chapter: &super::config::Chapter) -> Result<()> {
        let annotation = Annotation {
            start: self.elapsed,
            title: chapter.title.clone(),
            subtitle: chapter.subtitle.clone(),
            image: None,
            caption: Some(
                chapter
                    .prepared_image
                    .clone()
                    .context("chapter caption was not prepared")?,
            ),
        };
        self.event(&json!({"event":"video_annotation", "annotation":annotation}))?;
        self.annotations.push(annotation);
        Ok(())
    }
    fn slide(&mut self, slide: &super::config::Slide) -> Result<()> {
        let annotation = Annotation {
            start: self.elapsed,
            title: slide.title.clone().unwrap_or_default(),
            subtitle: String::new(),
            image: Some(
                slide
                    .prepared_image
                    .clone()
                    .context("slide image was not prepared")?,
            ),
            caption: None,
        };
        self.event(&json!({"event":"video_annotation", "annotation":annotation}))?;
        self.annotations.push(annotation);
        Ok(())
    }
    fn freeze(&mut self) -> Result<bool> {
        self.in_flight.clear();
        if !self.continuous || self.error.is_some() {
            self.frozen = true;
        } else if !self.freeze_sent
            && let Some(tx) = &self.tx
        {
            match tx.try_send(Work::Freeze) {
                Ok(()) => self.freeze_sent = true,
                Err(TrySendError::Full(_)) => {}
                Err(TrySendError::Disconnected(_)) => self.frozen = true,
            }
        }
        Ok(self.frozen)
    }
    fn start_recording(&mut self) -> Result<()> {
        if !self.recording_started {
            self.recording_started = true;
            self.ready = false;
        }
        Ok(())
    }
    fn ready(&self) -> bool {
        self.ready
    }
    fn screenshot(&mut self, name: &str) -> Result<()> {
        super::config::validate_screenshot(name)?;
        ensure!(
            self.pending.insert(name.into()),
            "screenshot already pending: {name}"
        );
        ensure!(
            !self.directory.join("screenshots").join(name).exists(),
            "screenshot already exists: {name}"
        );
        self.requested.push(name.into());
        Ok(())
    }
    fn screenshot_pending(&self) -> bool {
        !self.pending.is_empty() && self.error.is_none()
    }
    fn event(&mut self, event: &Value) -> Result<()> {
        serde_json::to_writer(&mut self.events, event)?;
        self.events.write_all(b"\n")?;
        self.events.flush()?;
        Ok(())
    }
    fn finish(&mut self, report: Value) -> Result<()> {
        self.report = Some(report);
        self.finish_time = Some(self.elapsed);
        self.finish_started = Some(Instant::now());
        self.finish_worker();
        Ok(())
    }
    fn finished(&mut self) -> Option<Result<()>> {
        self.drain();
        if !self.complete
            && self.report.is_some()
            && self.worker_result.is_some()
            && let Err(error) = self.write_result()
        {
            *self.outcome.lock().unwrap() =
                Some(Err(format!("cannot write scenario result: {error:#}")));
            self.complete = true;
            return Some(Err(error));
        }
        self.complete.then_some(Ok(()))
    }
}
impl Drop for NativeArtifacts {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(child) = self.process.lock().unwrap().as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if self.outcome.lock().unwrap().is_none() {
            *self.outcome.lock().unwrap() =
                Some(Err("Scenario interrupted before finalization".into()));
            let _ = fs::write(self.directory.join("result.json"), serde_json::to_vec_pretty(&json!({
                "version":1, "status":"failed", "error":"Scenario interrupted before finalization",
            })).unwrap());
        }
    }
}

struct Encoder {
    stdin: Option<ChildStdin>,
    process: Arc<Mutex<Option<Child>>>,
    size: [usize; 2],
    previous: Option<Arc<egui::ColorImage>>,
    frames: u64,
    captured: u64,
    duplicates: u64,
}
impl Encoder {
    fn new(
        ffmpeg: &Path,
        directory: &Path,
        fps: u32,
        size: [usize; 2],
        output_size: [u32; 2],
        process: Arc<Mutex<Option<Child>>>,
    ) -> Result<Self> {
        let dimensions = format!("{}x{}", size[0], size[1]);
        // Fullscreen displays may have a different aspect ratio than the output.
        let scale = format!(
            "scale={}:{}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={}:{}:(ow-iw)/2:(oh-ih)/2",
            output_size[0], output_size[1], output_size[0], output_size[1]
        );
        let mut child = Command::new(ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-n",
                "-f",
                "rawvideo",
                "-pixel_format",
                "rgba",
                "-video_size",
                &dimensions,
                "-framerate",
                &fps.to_string(),
                "-i",
                "pipe:0",
                "-an",
                "-vf",
                &scale,
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "20",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
            ])
            .arg(directory.join("video.mp4"))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(File::create(directory.join("encoder.log"))?)
            .spawn()
            .context("cannot start video encoder")?;
        let stdin = child.stdin.take();
        *process.lock().unwrap() = Some(child);
        Ok(Self {
            stdin,
            process,
            size,
            previous: None,
            frames: 0,
            captured: 0,
            duplicates: 0,
        })
    }
    fn repeat_to(&mut self, target: u64) -> Result<()> {
        while self.frames < target
            && let Some(previous) = &self.previous
        {
            self.stdin
                .as_mut()
                .unwrap()
                .write_all(previous.as_raw())
                .context("video encoder stopped; see encoder.log")?;
            self.frames += 1;
            self.duplicates += 1;
        }
        Ok(())
    }
    fn frame(&mut self, image: &Arc<egui::ColorImage>, time: f64, fps: u32) -> Result<()> {
        ensure!(
            image.size == self.size,
            "recording dimensions changed during the run"
        );
        let slot = (time * f64::from(fps)).round() as u64;
        if self.previous.is_none() {
            self.previous = Some(image.clone());
        }
        self.repeat_to(slot)?;
        if self.frames <= slot {
            self.stdin
                .as_mut()
                .unwrap()
                .write_all(image.as_raw())
                .context("video encoder stopped; see encoder.log")?;
            self.frames += 1;
        }
        self.previous = Some(image.clone());
        self.captured += 1;
        Ok(())
    }
    fn finish(mut self, duration: f64, fps: u32) -> Result<Value> {
        self.repeat_to((duration * f64::from(fps)).ceil() as u64)?;
        self.stdin = None;
        let start = Instant::now();
        loop {
            if let Some(status) = self.process.lock().unwrap().as_mut().unwrap().try_wait()? {
                ensure!(
                    status.success(),
                    "video encoder failed ({status}); see encoder.log"
                );
                break;
            }
            ensure!(
                start.elapsed() < Duration::from_secs(25),
                "video encoder did not finish"
            );
            thread::sleep(Duration::from_millis(25));
        }
        Ok(
            json!({"enabled":true,"file":"video.mp4","fps":fps,"encoded_frames":self.frames,"captured_frames":self.captured,"duplicated_frames":self.duplicates}),
        )
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        self.stdin = None;
        if let Some(mut child) = self.process.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
#[allow(clippy::too_many_arguments)]
fn encode(
    work: Receiver<Work>,
    replies: &mpsc::Sender<Reply>,
    directory: &Path,
    ffmpeg: &Path,
    fps: u32,
    capture_fps: u32,
    continuous: bool,
    size: [u32; 2],
    video: bool,
    process: Arc<Mutex<Option<Child>>>,
) -> Result<Value> {
    let mut encoder = None;
    let mut encoder_start = 0.;
    let mut display_capture: Option<x11::Capture> = None;
    let mut display_stats = None;
    let mut capture_ready = false;
    loop {
        if !capture_ready
            && let Some(capture) = &mut display_capture
            && capture.ready()?
        {
            capture_ready = true;
            let _ = replies.send(Reply::RecordingReady);
        }
        let work = match work.recv_timeout(Duration::from_millis(10)) {
            Ok(work) => work,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        match work {
            Work::Frame(frame) => {
                if continuous && frame.recording {
                    if display_capture.is_none() && display_stats.is_none() {
                        display_capture = Some(x11::Capture::start(
                            ffmpeg,
                            directory,
                            size,
                            capture_fps,
                            frame.origin_epoch,
                            process.clone(),
                        )?);
                    }
                } else if video && frame.recording {
                    if encoder.is_none() {
                        encoder_start = frame.time;
                        encoder = Some(Encoder::new(
                            ffmpeg,
                            directory,
                            fps,
                            frame.image.size,
                            size,
                            process.clone(),
                        )?);
                    }
                    encoder.as_mut().unwrap().frame(
                        &frame.image,
                        frame.time - encoder_start,
                        fps,
                    )?;
                }
                for name in &frame.names {
                    save_png(&frame.image, &directory.join("screenshots").join(name))?;
                }
                let _ = replies.send(Reply::Frame {
                    names: frame.names,
                    recording: frame.recording,
                });
            }
            Work::Freeze => {
                if let Some(capture) = display_capture.take() {
                    display_stats = Some(capture.finish()?);
                }
                let _ = replies.send(Reply::Frozen);
            }
            Work::Finish(duration, mut annotations) => {
                let mut stats = if let Some(stats) = display_stats.take() {
                    stats
                } else if let Some(encoder) = encoder {
                    let mut stats = encoder.finish(duration - encoder_start, fps)?;
                    stats["capture_start_seconds"] = json!(encoder_start);
                    stats["duration_seconds"] = json!(duration - encoder_start);
                    stats
                } else if !video {
                    json!({"enabled":false})
                } else {
                    bail!("video has no frames");
                };
                let offset = stats["capture_start_seconds"].as_f64().unwrap_or(0.);
                for annotation in &mut annotations {
                    annotation.start = (annotation.start - offset).max(0.);
                }
                fs::write(
                    directory.join("annotations.json"),
                    serde_json::to_vec_pretty(&annotations)?,
                )?;
                if video && (!annotations.is_empty() || continuous) {
                    annotations::composite(
                        ffmpeg,
                        directory,
                        size,
                        fps,
                        stats["duration_seconds"].as_f64().unwrap_or(duration),
                        &annotations,
                        &process,
                    )?;
                }
                stats["fps"] = json!(fps);
                stats["annotations"] = json!(annotations.len());
                return Ok(stats);
            }
        }
    }
    bail!("recording interrupted")
}
fn save_png(image: &egui::ColorImage, path: &Path) -> Result<()> {
    let file = File::create_new(path)?;
    let mut encoder = png::Encoder::new(
        BufWriter::new(file),
        image.size[0] as u32,
        image.size[1] as u32,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(image.as_raw())?;
    writer.finish()?;
    Ok(())
}
