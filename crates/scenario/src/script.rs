// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! POSIX shell transport. Each interpreter argument is quoted independently.
//! Long arguments use line continuations to stay below PTY canonical line limits.
fn quote(text: &str) -> String {
    let mut chunks = Vec::new();
    let mut chunk = String::new();
    for ch in text.chars() {
        if chunk.len() >= 256 {
            chunks.push(chunk);
            chunk = String::new();
        }
        chunk.push(ch);
    }
    chunks.push(chunk);
    chunks
        .iter()
        .map(|s| format!("'{}'", s.replace('\'', "'\\''")))
        .collect::<Vec<_>>()
        .join("\\\n")
}
pub(super) fn command(script: &str, interpreter: &[String], marker: &str, clear: bool) -> String {
    let arguments = interpreter
        .iter()
        .map(|s| quote(s))
        .collect::<Vec<_>>()
        .join(" ");
    // The child interpreter isolates `exit`, `exec`, and shell options. The raw
    // framing bytes cannot match the echo of their escaped printf spelling.
    // Erase the protocol line from the screen, retaining it in the byte stream.
    // Start a fresh line so commands without a trailing newline stay visible.
    let clear = if clear {
        "printf '\\033[2J\\033[H'; "
    } else {
        ""
    };
    format!(
        "{clear}printf '\\036{marker}-start\\037\\r\\033[2K'; ( {arguments} {} ); printf '\\n\\036{marker}:%d\\037\\r\\033[2K' \"$?\"\r",
        quote(script)
    )
}
/// Incremental command output, bounded independently of raw PTY observations.
/// The start frame separates echoed transport from actual interpreter output.
pub(super) struct Output {
    begin: Vec<u8>,
    end: Vec<u8>,
    pending: Vec<u8>,
    bytes: Vec<u8>,
    start: u64,
    started: bool,
    pub result: Option<i32>,
}
impl Output {
    pub fn new(marker: &str) -> Self {
        Self {
            begin: format!("\x1e{marker}-start\x1f\r\x1b[2K").into_bytes(),
            end: format!("\x1e{marker}:").into_bytes(),
            pending: vec![],
            bytes: vec![],
            start: 0,
            started: false,
            result: None,
        }
    }
    pub fn push(&mut self, bytes: &[u8]) {
        if self.result.is_some() {
            return;
        }
        self.pending.extend_from_slice(bytes);
        if !self.started {
            if let Some(index) = find(&self.pending, &self.begin) {
                self.pending.drain(..index + self.begin.len());
                self.started = true;
            } else {
                let remove = self.pending.len().saturating_sub(self.begin.len() - 1);
                self.pending.drain(..remove);
                return;
            }
        }
        while let Some(index) = find(&self.pending, &self.end) {
            let status = index + self.end.len();
            if let Some(length) = self.pending[status..].iter().position(|b| *b == 0x1f)
                && let Ok(text) = std::str::from_utf8(&self.pending[status..status + length])
                && let Ok(code) = text.parse::<i32>()
            {
                self.result = Some(code);
                self.retain(index);
                self.pending.clear();
                return;
            }
            // An incomplete status can only be a few bytes. Treat malformed
            // frames as ordinary output rather than retaining an unbounded tail.
            let invalid =
                self.pending[status..].contains(&0x1f) || self.pending.len() - status > 12;
            if invalid {
                self.retain(index + self.end.len());
            } else {
                self.retain(index);
                return;
            }
        }
        // Hold only a possible split marker; make all other output available
        // immediately, including prompts with no trailing newline.
        let keep = (1..self.end.len())
            .rev()
            .find(|n| self.pending.ends_with(&self.end[..*n]))
            .unwrap_or(0);
        self.retain(self.pending.len() - keep);
    }
    fn retain(&mut self, count: usize) {
        self.bytes.extend(self.pending.drain(..count));
        let remove = self.bytes.len().saturating_sub(1024 * 1024);
        self.bytes.drain(..remove);
        self.start += remove as u64;
    }
    pub fn cursor(&self) -> u64 {
        self.start + self.bytes.len() as u64
    }
    pub fn after(&self, cursor: u64) -> anyhow::Result<&[u8]> {
        anyhow::ensure!(
            cursor >= self.start,
            "command output expired; shorten the wait or reduce command output"
        );
        let offset = usize::try_from(cursor - self.start)?;
        anyhow::ensure!(offset <= self.bytes.len(), "invalid command output cursor");
        Ok(&self.bytes[offset..])
    }
}
fn find(bytes: &[u8], needle: &[u8]) -> Option<usize> {
    bytes
        .windows(needle.len())
        .position(|window| window == needle)
}
