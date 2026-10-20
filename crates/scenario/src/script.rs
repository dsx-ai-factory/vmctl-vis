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
        "{clear}( {arguments} {} ); printf '\\n\\036{marker}:%d\\037\\r\\033[2K' \"$?\"\r",
        quote(script)
    )
}
pub(super) fn exit_status(bytes: &[u8], marker: &str) -> Option<i32> {
    let prefix = format!("\x1e{marker}:");
    let start = bytes
        .windows(prefix.len())
        .position(|w| w == prefix.as_bytes())?
        + prefix.len();
    let end = bytes[start..].iter().position(|b| *b == 0x1f)? + start;
    std::str::from_utf8(&bytes[start..end]).ok()?.parse().ok()
}
