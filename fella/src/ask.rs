//! Talking with the person at the terminal: asking before a change, and
//! drawing a list as columns.

use std::io::{BufRead, IsTerminal, Write};
use std::process::{Command, Stdio};

use crate::paint::{BOLD, GREY, paint};

/// Whether there is a person to ask: the input is a terminal, not a pipe
/// or a file, as when a script or CI runs fella.
pub fn can_ask() -> bool {
    std::io::stdin().is_terminal()
}

/// Whether a person sees what is printed and can answer it.
pub fn in_terminal() -> bool {
    can_ask() && std::io::stdout().is_terminal()
}

/// The steps of a first setup, in `fella init`.
pub const STEPS: usize = 4;

/// Prints where a person is in a first setup.
pub fn step(number: usize, title: &str) {
    println!(
        "\n{}  {}",
        paint(GREY, &format!("Step {number} of {STEPS}")),
        paint(BOLD, title)
    );
}

/// Prints a question, and under it what helps to answer it.
pub fn heading(question: &str, help: &[&str]) {
    println!("\n{} {}", paint(BOLD, "◆"), paint(BOLD, question));
    for line in help {
        println!("  {}", paint(GREY, line));
    }
}

/// One line typed after a prompt. The input's end, Ctrl-D, is an error: with
/// no answer nothing should be made.
pub fn line(prompt: &str) -> Result<String, String> {
    print!("{prompt}{} ", paint(BOLD, "›"));
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    let mut typed = String::new();
    let read = std::io::stdin()
        .lock()
        .read_line(&mut typed)
        .map_err(|e| e.to_string())?;
    if read == 0 {
        println!();
        return Err("nothing was chosen, so nothing was made".into());
    }
    Ok(typed.trim().to_string())
}

/// Asks for one of `options`, each a name and what it means, and answers its
/// place in the list. Enter takes the first.
pub fn choose(question: &str, options: &[(&str, &str)]) -> Result<usize, String> {
    heading(question, &[]);
    for (n, (name, meaning)) in options.iter().enumerate() {
        println!("\n  {}  {name}", paint(BOLD, &(n + 1).to_string()));
        for line in meaning.lines() {
            println!("     {}", paint(GREY, line));
        }
    }
    let numbers: Vec<String> = (1..=options.len()).map(|n| n.to_string()).collect();
    let prompt = format!("\n  Type {}. Enter takes 1. ", numbers.join(" or "));
    loop {
        let typed = line(&prompt)?;
        if typed.is_empty() {
            return Ok(0);
        }
        // `parse` fails on anything that is not a number, which is asked
        // again, as a number out of the list is.
        match typed.parse::<usize>() {
            Ok(n) if (1..=options.len()).contains(&n) => return Ok(n - 1),
            _ => {}
        }
    }
}

/// Asks a question that is yes when Enter is pressed.
pub fn yes_unless_no(question: &str) -> Result<bool, String> {
    let typed = line(&format!("  {question} [Y/n] "))?;
    Ok(matches!(typed.to_lowercase().as_str(), "" | "y" | "yes"))
}

/// Reads a line without showing it. A small shell script turns the
/// terminal's echo off and, however it ends, Ctrl-C too, on again.
pub fn secret(prompt: &str) -> Result<String, String> {
    print!("{prompt}{} ", paint(BOLD, "›"));
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    let script = "trap 'stty echo' EXIT; trap 'exit 130' INT TERM; stty -echo; IFS= read -r typed; printf %s \"$typed\"";
    let out = Command::new("sh")
        .args(["-c", script])
        .stdin(Stdio::inherit())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("sh: {e}"))?;
    println!();
    if !out.status.success() {
        return Err("nothing was typed, so nothing was made".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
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
