//! `fella logs`: the end of a process's log, and what is written to it after,
//! like `tail -f`. Read with plain file reads every few hundred
//! milliseconds: simple, and the same on every system.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::Duration;

/// Prints the last `lines` lines of the file at `path`, then, with
/// `follow`, whatever is added, until the program is stopped.
pub fn tail(path: &Path, lines: usize, follow: bool) -> Result<(), String> {
    let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut text = String::new();
    file.read_to_string(&mut text)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    print!("{}", last_lines(&text, lines));
    let mut at = text.len() as u64;
    let mut out = std::io::stdout();
    let _ = out.flush();
    if !follow {
        return Ok(());
    }
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if len < at {
            // Cut short or replaced: read it again from the start.
            at = 0;
        }
        if len > at {
            file.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
            let mut more = Vec::new();
            file.read_to_end(&mut more).map_err(|e| e.to_string())?;
            at += more.len() as u64;
            let _ = out.write_all(&more);
            let _ = out.flush();
        }
    }
}

/// The last `n` lines of `text`, each with its line end.
fn last_lines(text: &str, n: usize) -> &str {
    if n == 0 {
        return "";
    }
    // Skip a final line end, then count back n line ends.
    let body = text.strip_suffix('\n').unwrap_or(text);
    match body.rmatch_indices('\n').nth(n - 1) {
        Some((i, _)) => &text[i + 1..],
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_lines_are_kept_whole() {
        let t = "a\nb\nc\nd\n";
        assert_eq!(last_lines(t, 2), "c\nd\n");
        assert_eq!(last_lines(t, 10), t);
        assert_eq!(last_lines("x\ny", 1), "y");
        assert_eq!(last_lines(t, 0), "");
    }
}
