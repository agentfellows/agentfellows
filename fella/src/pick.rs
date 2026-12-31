//! A list a person chooses from with the arrow keys, or by typing part of a
//! name. The standard library cannot read single keys, so `stty`, which every
//! Unix has, puts the terminal in the mode that sends them.

use std::io::{BufRead, Write};
use std::process::{Command, Stdio};

use crate::ask;
use crate::paint::{BOLD, CYAN, GREY, good, paint};

/// The most rows of a list shown at once.
const ROWS: usize = 8;

/// One row: its name, and what helps to choose it.
pub struct Item {
    pub name: String,
    pub note: String,
}

#[derive(Debug, PartialEq)]
pub enum Picked {
    /// The place in the list of the row chosen.
    Listed(usize),
    /// What was typed, which the list does not have.
    Typed(String),
}

/// A key, as far as a list needs to tell them apart.
#[derive(Debug, PartialEq)]
enum Key {
    Up,
    Down,
    Enter,
    Back,
    Stop,
    Letter(char),
}

/// Asks for one of `items`. Where `other` is true, a name that is not in the
/// list can be typed.
pub fn pick(question: &str, help: &[&str], items: &[Item], other: bool) -> Result<Picked, String> {
    ask::heading(question, help);
    let mut list = List {
        items,
        other,
        typed: String::new(),
        at: 0,
    };
    let terminal = Terminal::keys_one_by_one()?;
    let mut drawn = 0;
    loop {
        // Up to the first row drawn, and away with all below it.
        let up = if drawn > 0 {
            format!("\x1b[{drawn}A")
        } else {
            String::new()
        };
        let lines = list.lines(terminal.width);
        print!("{up}\r\x1b[J{}\n", lines.join("\n"));
        std::io::stdout().flush().map_err(|e| e.to_string())?;
        drawn = lines.len();
        for key in read_keys()? {
            match key {
                Key::Stop => return Err("nothing was chosen, so nothing was made".into()),
                Key::Enter => {
                    let Some(picked) = list.picked() else {
                        break;
                    };
                    let name = match &picked {
                        Picked::Listed(n) => &items[*n].name,
                        Picked::Typed(name) => name,
                    };
                    println!("\x1b[{drawn}A\r\x1b[J  {} {name}", good());
                    return Ok(picked);
                }
                key => list.press(key),
            }
        }
    }
}

/// The list as it is now: what was typed, and the row the mark is on.
struct List<'a> {
    items: &'a [Item],
    other: bool,
    typed: String,
    at: usize,
}

impl List<'_> {
    /// The rows that match what was typed, the closest first. The sort keeps
    /// the list's order among equals.
    fn matching(&self) -> Vec<usize> {
        let typed = self.typed.to_lowercase();
        let far = |n: &usize| {
            let name = self.items[*n].name.to_lowercase();
            if name == typed {
                0
            } else if name.starts_with(&typed) {
                1
            } else if name.contains(&typed) {
                2
            } else {
                3
            }
        };
        let mut rows: Vec<usize> = (0..self.items.len()).filter(|n| far(n) < 3).collect();
        rows.sort_by_key(far);
        rows
    }

    /// Whether what was typed is offered as a name of its own.
    fn offers_typed(&self) -> bool {
        self.other && !self.typed.is_empty() && !self.items.iter().any(|i| i.name == self.typed)
    }

    fn picked(&self) -> Option<Picked> {
        match self.matching().get(self.at) {
            Some(n) => Some(Picked::Listed(*n)),
            None if self.offers_typed() => Some(Picked::Typed(self.typed.clone())),
            None => None,
        }
    }

    fn press(&mut self, key: Key) {
        let rows = self.matching().len() + usize::from(self.offers_typed());
        match key {
            Key::Up => self.at = self.at.saturating_sub(1),
            Key::Down if self.at + 1 < rows => self.at += 1,
            Key::Letter(c) => {
                self.typed.push(c);
                self.at = 0;
            }
            Key::Back => {
                self.typed.pop();
                self.at = 0;
            }
            _ => {}
        }
    }

    fn lines(&self, width: usize) -> Vec<String> {
        let wide = self.items.iter().map(|i| i.name.chars().count()).max();
        let wide = wide.unwrap_or(0);
        let mut rows: Vec<(String, String)> = self
            .matching()
            .iter()
            .map(|n| (self.items[*n].name.clone(), self.items[*n].note.clone()))
            .collect();
        if self.offers_typed() {
            rows.push((format!("Use {}", self.typed), String::new()));
        }
        // The rows around the mark, when there are more than fit.
        let from = (self.at + 1).saturating_sub(ROWS);
        let more = rows.len().saturating_sub(from + ROWS);
        let typed = if self.typed.is_empty() {
            paint(GREY, "type to search")
        } else {
            self.typed.clone()
        };
        let mut lines = vec![format!("  {} {typed}", paint(BOLD, "›"))];
        for (n, (name, note)) in rows.iter().enumerate().skip(from).take(ROWS) {
            // A line longer than the terminal would wrap, and be drawn wrong.
            let name: String = format!("{name:<wide$}").chars().take(width - 7).collect();
            let left = width - 7 - name.chars().count();
            let note: String = note.chars().take(left.saturating_sub(2)).collect();
            lines.push(if n == self.at {
                format!(
                    "  {} {}  {}",
                    paint(CYAN, "●"),
                    paint(CYAN, &name),
                    paint(GREY, &note)
                )
            } else {
                format!("  {} {name}  {}", paint(GREY, "○"), paint(GREY, &note))
            });
        }
        if rows.is_empty() {
            lines.push(format!("  {}", paint(GREY, "Nothing has that name.")));
        }
        let rest = if more > 0 {
            format!("{more} more below. ")
        } else {
            String::new()
        };
        let keys: String = format!("{rest}↑ ↓ to move, Enter to choose")
            .chars()
            .take(width - 3)
            .collect();
        lines.push(format!("  {}", paint(GREY, &keys)));
        lines
    }
}

/// The keys in one read: an arrow is three bytes that arrive together.
fn read_keys() -> Result<Vec<Key>, String> {
    let mut input = std::io::stdin().lock();
    let bytes = input.fill_buf().map_err(|e| e.to_string())?;
    if bytes.is_empty() {
        return Ok(vec![Key::Stop]);
    }
    let (keys, used) = keys(bytes);
    input.consume(used);
    Ok(keys)
}

/// The keys `bytes` hold, up to the first Enter, and how many bytes those
/// are: what follows it is for the next question.
fn keys(bytes: &[u8]) -> (Vec<Key>, usize) {
    let mut keys = Vec::new();
    let mut n = 0;
    while n < bytes.len() {
        let rest = &bytes[n..];
        let (key, used) = match rest {
            // `[` or `O`, as the terminal's cursor keys are set.
            [0x1b, b'[' | b'O', b'A', ..] => (Some(Key::Up), 3),
            [0x1b, b'[' | b'O', b'B', ..] => (Some(Key::Down), 3),
            // Another key's sequence, such as Left's, is passed over.
            [0x1b, b'[' | b'O', ..] => {
                let end = rest[2..].iter().position(|b| (0x40..=0x7e).contains(b));
                (None, end.map_or(rest.len(), |e| e + 3))
            }
            [b'\r' | b'\n', ..] => (Some(Key::Enter), 1),
            [0x7f | 0x08, ..] => (Some(Key::Back), 1),
            // Ctrl-C and Ctrl-D, which the terminal no longer acts on.
            [0x03 | 0x04, ..] => (Some(Key::Stop), 1),
            [b, ..] if b.is_ascii_graphic() => (Some(Key::Letter(char::from(*b))), 1),
            _ => (None, 1),
        };
        n += used;
        let last = matches!(key, Some(Key::Enter | Key::Stop));
        keys.extend(key);
        if last {
            break;
        }
    }
    (keys, n)
}

/// The terminal while a list is shown. Dropped, however the list ends, it is
/// as it was before.
struct Terminal {
    before: String,
    width: usize,
}

impl Terminal {
    fn keys_one_by_one() -> Result<Terminal, String> {
        let before = stty(&["-g"])?;
        // `size` answers rows and columns; 0 where it is not known.
        let width = stty(&["size"])
            .ok()
            .and_then(|s| s.split(' ').nth(1)?.parse().ok())
            .filter(|w| *w > 0)
            .unwrap_or(80)
            .max(30);
        let terminal = Terminal { before, width };
        // Ctrl-C comes as a key too, so the terminal is always set back.
        stty(&["-icanon", "-echo", "-isig", "min", "1", "time", "0"])?;
        Ok(terminal)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = stty(&[&self.before]);
    }
}

fn stty(args: &[&str]) -> Result<String, String> {
    let out = Command::new("stty")
        .args(args)
        .stdin(Stdio::inherit())
        .output()
        .map_err(|e| format!("stty: {e}"))?;
    if !out.status.success() {
        return Err("this terminal cannot show a list to choose from".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> Vec<Item> {
        ["kimi-k3.2-flash", "kimi-k3", "other-kimi"]
            .map(|name| Item {
                name: name.into(),
                note: "a note".into(),
            })
            .into()
    }

    fn typing<'a>(items: &'a [Item], typed: &str) -> List<'a> {
        let mut list = List {
            items,
            other: true,
            typed: String::new(),
            at: 0,
        };
        for key in keys(typed.as_bytes()).0 {
            list.press(key);
        }
        list
    }

    #[test]
    fn the_closest_name_comes_first() {
        let items = items();
        let picked = |typed| typing(&items, typed).picked();
        assert_eq!(picked(""), Some(Picked::Listed(0)));
        assert_eq!(picked("kimi-k3"), Some(Picked::Listed(1)));
        assert_eq!(picked("OTHER"), Some(Picked::Listed(2)));
        assert_eq!(picked("kimi-k4"), Some(Picked::Typed("kimi-k4".into())));
        // Down to the last row and no further, then up one.
        assert_eq!(picked("\x1b[B\x1b[B\x1b[B\x1b[A"), Some(Picked::Listed(1)));
        assert_eq!(picked("x\x7f"), Some(Picked::Listed(0)));
        // Part of a name in the list can still be a name of its own.
        let own = typing(&items, "kimi\x1b[B\x1b[B\x1b[B").picked();
        assert_eq!(own, Some(Picked::Typed("kimi".into())));
    }

    #[test]
    fn what_follows_enter_is_left_for_the_next_question() {
        assert_eq!(keys(b"a\nb"), (vec![Key::Letter('a'), Key::Enter], 2));
        assert_eq!(keys(b"\x1b[1;5Cz"), (vec![Key::Letter('z')], 7));
        assert_eq!(keys(b"\x03"), (vec![Key::Stop], 1));
    }

    #[test]
    fn no_line_is_wider_than_the_terminal() {
        for line in typing(&items(), "k").lines(30) {
            assert!(line.chars().count() <= 30, "{line:?}");
        }
    }
}
