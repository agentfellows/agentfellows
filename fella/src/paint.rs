//! Colour for a person reading a terminal. Into a pipe or a file, or with
//! NO_COLOR set (no-color.org), text is left as it is.

use std::io::IsTerminal;

// ANSI escape codes. The named colours are the terminal's own, so they
// suit its theme.
pub const BOLD: &str = "\x1b[1m";
pub const GREEN: &str = "\x1b[32m";
pub const RED: &str = "\x1b[31m";
pub const YELLOW: &str = "\x1b[33m";
pub const CYAN: &str = "\x1b[36m";
pub const GREY: &str = "\x1b[38;2;128;128;128m";
pub const RESET: &str = "\x1b[0m";

pub fn on() -> bool {
    std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

pub fn paint(code: &str, text: &str) -> String {
    if on() {
        format!("{code}{text}{RESET}")
    } else {
        text.to_string()
    }
}

/// The mark of a step that went well.
pub fn good() -> String {
    paint(GREEN, "✓")
}

/// The mark of something to know about, which stops nothing.
pub fn note() -> String {
    paint(YELLOW, "!")
}

/// The mark of a step that failed.
pub fn bad() -> String {
    paint(RED, "✗")
}
