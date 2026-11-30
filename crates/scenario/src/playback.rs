// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Execution time excludes manual pauses; artifact time always uses wall time.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Paused,
    Next,
    Continue,
    RunToEnd,
}
impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Paused => "paused",
            Self::Next => "next",
            Self::Continue => "continue",
            Self::RunToEnd => "run_to_end",
        }
    }
}

pub(super) struct Playback {
    pub mode: Mode,
    paused_at: Option<f64>,
    paused_time: f64,
}
impl Playback {
    pub fn new(paused: bool) -> Self {
        Self {
            mode: if paused { Mode::Paused } else { Mode::Continue },
            paused_at: None,
            paused_time: 0.,
        }
    }
    pub fn time(&mut self, now: f64) -> f64 {
        if self.mode == Mode::Paused {
            self.paused_at.get_or_insert(now);
        }
        self.paused_at.unwrap_or(now) - self.paused_time
    }
    pub fn set_mode(&mut self, mode: Mode, now: f64) {
        self.time(now);
        if mode != Mode::Paused {
            if let Some(start) = self.paused_at.take() {
                self.paused_time += now - start;
            }
        } else {
            self.paused_at.get_or_insert(now);
        }
        self.mode = mode;
    }
}
