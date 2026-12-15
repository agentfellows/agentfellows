//! Talking with the person at the terminal: asking before a change, and
//! drawing a list as columns.

use std::io::{BufRead, IsTerminal, Write};

/// Whether there is a person to ask: the input is a terminal, not a pipe
/// or a file, as when a script or CI runs fella.
pub fn can_ask() -> bool {
    std::io::stdin().is_terminal()
}

/// Asks `question` and waits for an answer; only `y` or `yes` is a yes.
/// The question goes to standard error, so `--json` output stays JSON.
pub fn yes(question: &str) -> Result<bool, String> {
    eprint!("{question} [y/N] ");
    std::io::stderr().flush().map_err(|e| e.to_string())?;
    let mut answer = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut answer)
        .map_err(|e| e.to_string())?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}

/// Rows as columns, each as wide as its widest cell, the first row the
/// heading. The last column is not padded.
pub fn table(rows: &[Vec<String>]) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns)
        .map(|c| {
            rows.iter()
                .filter_map(|r| r.get(c))
                .map(|s| s.chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut out = String::new();
    for row in rows {
        let mut line = String::new();
        for (c, cell) in row.iter().enumerate() {
            if c + 1 < row.len() {
                // `{:<w$}` pads on the right to `w` characters.
                line.push_str(&format!("{cell:<w$}  ", w = widths[c]));
            } else {
                line.push_str(cell);
            }
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// A size as people read it: 812 B, 4.1 KB, 1.2 MB.
pub fn size(bytes: u64) -> String {
    match bytes {
        b if b < 1024 => format!("{b} B"),
        b if b < 1024 * 1024 => format!("{:.1} KB", b as f64 / 1024.0),
        b => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
    }
}

/// Names joined with commas, or `none`.
pub fn names(list: &[String]) -> String {
    if list.is_empty() {
        "none".to_string()
    } else {
        list.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_line_up() {
        let rows = vec![
            vec!["NAME".to_string(), "VERSION".to_string()],
            vec!["brand-voice".to_string(), "3".to_string()],
        ];
        assert_eq!(table(&rows), "NAME         VERSION\nbrand-voice  3\n");
    }

    #[test]
    fn sizes_read_plainly() {
        assert_eq!(size(812), "812 B");
        assert_eq!(size(4200), "4.1 KB");
        assert_eq!(size(3 << 20), "3.0 MB");
    }
}
