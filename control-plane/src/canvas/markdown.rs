//! The narrow Markdown a `Text` block holds: paragraphs, `-` and `1.`
//! lists, and in a line `**bold**`, `*italic*`, `` `code` `` and
//! `[text](https://link)`. Anything else is plain text, on purpose: HTML,
//! headings, images and links to anything but https are written back
//! escaped, so a stranger's words in a block cannot become markup.
//!
//! This is a port of agent-canvas's `renderer/markdown.js` (its text-form
//! half). The parser makes a small tree first, then writes it out again.

use super::js;

/// A piece of a line.
enum Inline {
    Text(String),
    Code(String),
    Strong(Vec<Inline>),
    Em(Vec<Inline>),
    Link { href: String, children: Vec<Inline> },
}

/// A paragraph (its lines) or a list (its items; a list is one level deep).
enum Block {
    Paragraph(Vec<Vec<Inline>>),
    List {
        ordered: bool,
        start: u64,
        items: Vec<Vec<Inline>>,
    },
}

/// Emphasis inside emphasis stops here, so input cannot nest for ever.
const MAX_DEPTH: usize = 4;

/// An address kept only if it is a plain `https` URL with a host, written
/// as the URL standard normalises it (`https://example.com` becomes
/// `https://example.com/`).
fn https_url(text: &str) -> Option<String> {
    let url = url::Url::parse(text).ok()?;
    let has_host = url.host_str().is_some_and(|host| !host.is_empty());
    (url.scheme() == "https" && has_host).then(|| url.to_string())
}

/// Where a closing `*` for an opening one is, from `from`, skipping `**`.
fn closing_star(src: &[char], from: usize) -> Option<usize> {
    let mut i = from;
    while i < src.len() {
        if src[i] == '\\' {
            i += 1;
        } else if src[i] == '*' {
            if src.get(i + 1) == Some(&'*') {
                i += 1;
            } else {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

/// The position of `needle` in `src` at or after `from`.
fn find(src: &[char], needle: &[char], from: usize) -> Option<usize> {
    (from..src.len()).find(|&i| src[i..].starts_with(needle))
}

/// Reads `[label](target)` at `at`, as the regex `\[([^\]]*)\]\(([^)\s]*)\)`
/// does, when `image` is false; for the image form `![alt](target)` the
/// target may hold spaces. Returns the label, the target and the length.
fn bracket_link(
    src: &[char],
    at: usize,
    spaces_in_target: bool,
) -> Option<(String, String, usize)> {
    let mut i = at + 1; // past "["
    let label_start = i;
    while i < src.len() && src[i] != ']' {
        i += 1;
    }
    let label: String = src.get(label_start..i)?.iter().collect();
    if src.get(i) != Some(&']') || src.get(i + 1) != Some(&'(') {
        return None;
    }
    i += 2;
    let target_start = i;
    while i < src.len() && src[i] != ')' && (spaces_in_target || !js::is_space(src[i])) {
        i += 1;
    }
    if src.get(i) != Some(&')') {
        return None;
    }
    let target: String = src[target_start..i].iter().collect();
    Some((label, target, i + 1 - at))
}

fn parse_inline(src: &[char], depth: usize, in_link: bool) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut buf = String::new();
    // Puts the plain text gathered so far into the list.
    fn flush(buf: &mut String, out: &mut Vec<Inline>) {
        if !buf.is_empty() {
            out.push(Inline::Text(std::mem::take(buf)));
        }
    }
    let mut i = 0;
    while i < src.len() {
        let ch = src[i];
        let next = src.get(i + 1).copied();

        // A backslash shows the next mark as itself.
        if ch == '\\' && next.is_some_and(|n| "\\`*[]()!".contains(n)) {
            buf.push(src[i + 1]);
            i += 2;
            continue;
        }

        if ch == '`'
            && let Some(end) = find(src, &['`'], i + 1).filter(|&end| end > i + 1)
        {
            flush(&mut buf, &mut out);
            out.push(Inline::Code(src[i + 1..end].iter().collect()));
            i = end + 1;
            continue;
        }

        if depth < MAX_DEPTH
            && ch == '*'
            && next == Some('*')
            && let Some(end) = find(src, &['*', '*'], i + 2).filter(|&end| end > i + 2)
        {
            flush(&mut buf, &mut out);
            out.push(Inline::Strong(parse_inline(
                &src[i + 2..end],
                depth + 1,
                in_link,
            )));
            i = end + 2;
            continue;
        }

        if depth < MAX_DEPTH
            && ch == '*'
            && next.is_some_and(|n| n != '*' && n != ' ')
            && let Some(end) = closing_star(src, i + 1).filter(|&end| end > i + 1)
        {
            flush(&mut buf, &mut out);
            out.push(Inline::Em(parse_inline(
                &src[i + 1..end],
                depth + 1,
                in_link,
            )));
            i = end + 1;
            continue;
        }

        // Image syntax stays the text it was: never drawn, never fetched.
        if ch == '!'
            && next == Some('[')
            && let Some((_, _, length)) = bracket_link(src, i + 1, true)
        {
            buf.extend(&src[i..i + 1 + length]);
            i += 1 + length;
            continue;
        }

        if ch == '['
            && !in_link
            && let Some((label, target, length)) = bracket_link(src, i, false)
        {
            match https_url(&target) {
                Some(href) => {
                    flush(&mut buf, &mut out);
                    let label: Vec<char> = label.chars().collect();
                    out.push(Inline::Link {
                        href,
                        children: parse_inline(&label, depth + 1, true),
                    });
                }
                // Not https: shown as the text it was, so no one is led to it.
                None => buf.extend(&src[i..i + length]),
            }
            i += length;
            continue;
        }

        buf.push(ch);
        i += 1;
    }
    flush(&mut buf, &mut out);
    out
}

fn inline_of(text: &str) -> Vec<Inline> {
    let chars: Vec<char> = text.chars().collect();
    parse_inline(&chars, 0, false)
}

/// What follows a list marker, when the line is `  - item` (a `-`, `*` or
/// `+`, then white space, then the text). `.` in the original pattern does
/// not match a few line breaks, so a line holding one is no item.
fn bullet_item(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches(js::is_space);
    let rest = rest.strip_prefix(['-', '*', '+'])?;
    item_text(rest)
}

/// `  12. item` or `  12) item`: one to nine digits, a stop or bracket, white
/// space, then the text. Returns the number and the text.
fn numbered_item(line: &str) -> Option<(u64, &str)> {
    let rest = line.trim_start_matches(js::is_space);
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if !(1..=9).contains(&digits) {
        return None;
    }
    let number = rest[..digits].parse().ok()?;
    let after = rest[digits..].strip_prefix(['.', ')'])?;
    Some((number, item_text(after)?))
}

/// The text after a marker: at least one white space character, all of the
/// white space skipped, and no line break (other than the one already cut).
fn item_text(after_marker: &str) -> Option<&str> {
    if !after_marker.starts_with(js::is_space) {
        return None;
    }
    let text = after_marker.trim_start_matches(js::is_space);
    if text.contains(['\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    Some(text)
}

/// Splits text into paragraphs and lists. An indented line after an item
/// carries on that item.
fn parse(src: &str) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    // Whether the last block is still open for more lines or items.
    let mut open = false;
    for line in src.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let item = match (bullet_item(line), numbered_item(line)) {
            (Some(text), _) => Some((false, 1, text)),
            (None, Some((number, text))) => Some((true, number, text)),
            (None, None) => None,
        };
        if let Some((numbered, number, text)) = item {
            let same_kind = open
                && matches!(blocks.last(), Some(Block::List { ordered, .. }) if *ordered == numbered);
            if !same_kind {
                blocks.push(Block::List {
                    ordered: numbered,
                    start: number,
                    items: Vec::new(),
                });
            }
            open = true;
            if let Some(Block::List { items, .. }) = blocks.last_mut() {
                items.push(inline_of(text));
            }
        } else if js::trim(line).is_empty() {
            open = false;
        } else {
            match blocks.last_mut() {
                Some(Block::List { items, .. }) if open && line.starts_with(js::is_space) => {
                    if let Some(last) = items.last_mut() {
                        last.push(Inline::Text(" ".to_string()));
                        last.extend(inline_of(js::trim(line)));
                    }
                }
                Some(Block::Paragraph(lines)) if open => lines.push(inline_of(js::trim(line))),
                _ => {
                    blocks.push(Block::Paragraph(vec![inline_of(js::trim(line))]));
                    open = true;
                }
            }
        }
    }
    blocks
}

/// Escapes a string so Markdown shows it as written: no emphasis, no links,
/// no images, no HTML, no table cell broken by a pipe.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\`*[]<>|".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    // A line that starts like a heading, a quote or a list item is escaped too.
    let body = out.trim_start_matches(js::is_space);
    let space = out.len() - body.len();
    let mark_length = if body.starts_with(['#', '>', '+', '-']) {
        1
    } else {
        let digits = body.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && body[digits..].starts_with(['.', ')']) {
            digits + 1
        } else {
            0
        }
    };
    if mark_length > 0 && body[mark_length..].starts_with(js::is_space) {
        let (lead, rest) = out.split_at(space);
        return format!("{lead}\\{rest}");
    }
    out
}

fn inline_to_markdown(nodes: &[Inline]) -> String {
    nodes
        .iter()
        .map(|node| match node {
            Inline::Text(text) => escape(text),
            Inline::Code(text) => {
                let fence = if text.contains('`') { "``" } else { "`" };
                format!("{fence}{text}{fence}")
            }
            Inline::Strong(children) => format!("**{}**", inline_to_markdown(children)),
            Inline::Em(children) => format!("*{}*", inline_to_markdown(children)),
            Inline::Link { href, children } => {
                format!("[{}]({href})", inline_to_markdown(children))
            }
        })
        .collect()
}

/// Narrow Markdown written back out as safe Markdown: whatever the parser
/// showed as plain text is escaped.
pub fn to_markdown(src: &str) -> String {
    parse(src)
        .iter()
        .map(|block| match block {
            Block::Paragraph(lines) => lines
                .iter()
                .map(|line| inline_to_markdown(line))
                .collect::<Vec<_>>()
                .join("  \n"),
            Block::List {
                ordered,
                start,
                items,
            } => items
                .iter()
                .enumerate()
                .map(|(n, item)| {
                    let marker = if *ordered {
                        format!("{}.", start + n as u64)
                    } else {
                        "-".to_string()
                    };
                    format!("{marker} {}", inline_to_markdown(item))
                })
                .collect::<Vec<_>>()
                .join("\n"),
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Like [`to_markdown`], for a field that must stay on one line.
pub fn to_inline_markdown(src: &str) -> String {
    let one_line = one_line(src);
    inline_to_markdown(&inline_of(js::trim(&one_line)))
}

/// Every run of white space that holds a line break becomes one space
/// (`replace(/\s*\n\s*/g, " ")`).
pub fn one_line(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut run = String::new();
    // Closes a white space run: a single space if it held a line break.
    fn end_run(run: &mut String, out: &mut String) {
        if run.contains('\n') {
            out.push(' ');
        } else {
            out.push_str(run);
        }
        run.clear();
    }
    for c in src.chars() {
        if js::is_space(c) {
            run.push(c);
        } else {
            end_run(&mut run, &mut out);
            out.push(c);
        }
    }
    end_run(&mut run, &mut out);
    out
}
