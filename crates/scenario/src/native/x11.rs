//! Continuous capture of the runner's private display. This never opens the
//! user's desktop and does not use egui's asynchronous screenshot readback.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

pub(super) struct Capture {
    process: Arc<Mutex<Option<Child>>>,
    directory: PathBuf,
    fps: u32,
    origin_epoch: f64,
}
impl Capture {
    pub fn start(
        ffmpeg: &Path,
        directory: &Path,
        size: [u32; 2],
        fps: u32,
        origin_epoch: f64,
        process: Arc<Mutex<Option<Child>>>,
    ) -> Result<Self> {
        ensure!(
            std::env::var_os("VMCTL_VIZ_HEADLESS_CHILD").is_some(),
            "Continuous capture requires the private display"
        );
        let display = std::env::var("DISPLAY").context("Private display is unavailable")?;
        let dimensions = format!("{}x{}", size[0], size[1]);
        let child = Command::new(ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "verbose",
                "-debug_ts",
                "-n",
                "-thread_queue_size",
                "8",
                "-f",
                "x11grab",
                "-draw_mouse",
                "0",
                "-framerate",
                &fps.to_string(),
                "-video_size",
                &dimensions,
                "-i",
                &display,
                "-an",
                "-vf",
                "setpts=PTS-STARTPTS",
                "-vsync",
                "0",
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "18",
                "-threads",
                "8",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
                "-progress",
            ])
            .arg(directory.join("capture-progress.txt"))
            .arg(directory.join("video.mp4"))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(File::create(directory.join("encoder.log"))?)
            .spawn()
            .context("Cannot start continuous display capture")?;
        *process.lock().unwrap() = Some(child);
        Ok(Self {
            process,
            directory: directory.into(),
            fps,
            origin_epoch,
        })
    }
    pub fn finish(self) -> Result<Value> {
        {
            let mut guard = self.process.lock().unwrap();
            let child = guard.as_mut().context("Display capture disappeared")?;
            if let Some(input) = child.stdin.as_mut() {
                // FFmpeg's normal quit drains its encoder and writes the MP4 index.
                let _ = input.write_all(b"q\n");
            }
        }
        let started = Instant::now();
        loop {
            if let Some(status) = self.process.lock().unwrap().as_mut().unwrap().try_wait()? {
                ensure!(status.success(), "Display capture failed; see encoder.log");
                break;
            }
            ensure!(
                started.elapsed() < Duration::from_secs(20),
                "Display capture did not finish"
            );
            thread::sleep(Duration::from_millis(10));
        }
        let log = fs::read_to_string(self.directory.join("encoder.log"))?;
        // x11grab timestamps use microseconds since the Unix epoch. Preserve the
        // real input timestamps, including gaps, instead of generating filler.
        let timestamps = log
            .lines()
            .filter(|line| line.starts_with("demuxer -> "))
            .filter_map(|line| {
                line.split_whitespace()
                    .find_map(|word| word.strip_prefix("pkt_pts:")?.parse::<i64>().ok())
            })
            .collect::<Vec<_>>();
        ensure!(
            timestamps.len() > 1,
            "Display capture produced no timed frames; see encoder.log"
        );
        let duration = (*timestamps.last().unwrap() - timestamps[0]) as f64 / 1_000_000.
            + 1. / f64::from(self.fps);
        let offset = timestamps[0] as f64 / 1_000_000. - self.origin_epoch;
        ensure!(
            (-1. ..=86400.).contains(&offset),
            "Display capture clock differs from the scenario clock"
        );
        let frames = timestamps.len();
        let actual_fps = frames as f64 / duration;
        ensure!(
            actual_fps >= f64::from(self.fps) * 0.9,
            "Display capture fell behind: {actual_fps:.1} of {} FPS; reduce capture_fps or viewport size",
            self.fps
        );
        let max_gap_ms = timestamps
            .windows(2)
            .map(|pair| pair[1] - pair[0])
            .max()
            .unwrap_or(0) as f64
            / 1000.;
        Ok(
            json!({"enabled":true, "file":"video.mp4", "capture":"private_display",
            "capture_fps":self.fps, "captured_frames":frames, "capture_duplicated_frames":0, "max_capture_gap_ms":max_gap_ms,
            "actual_capture_fps":frames as f64 / duration, "duration_seconds":duration,
            "capture_start_seconds":offset}),
        )
    }
}
