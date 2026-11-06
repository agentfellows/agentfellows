//! The tools agents see (RFC 0001, Two layers), the same over any
//! backend: reading tools always, and the tools that change files only
//! when the place may be changed. Each answers in text, saying when a
//! limit cut it short.

use serde_json::{Value, json};

use crate::backend::{Backend, Entry, Kind};
use crate::path::Rel;

/// The most bytes of a file read or written.
pub const MAX_FILE: usize = 1 << 20;
/// The most entries a folder lists.
pub const MAX_LIST: usize = 1_000;
/// The most files search reads, and the most matches it answers.
pub const MAX_SEARCHED: usize = 2_000;
pub const MAX_MATCHES: usize = 50;
/// How deep a listing of everything inside a folder goes.
const MAX_DEPTH: usize = 3;

/// One tool, as MCP lists it.
fn tool(name: &str, title: &str, description: &str, schema: Value, hints: Value) -> Value {
    json!({ "name": name, "title": title, "description": description,
            "inputSchema": schema, "annotations": hints })
}

fn reads() -> Value {
    json!({ "readOnlyHint": true, "destructiveHint": false, "openWorldHint": false })
}

fn writes(destructive: bool) -> Value {
    json!({ "readOnlyHint": false, "destructiveHint": destructive, "openWorldHint": false })
}

fn path_schema(about: &str) -> Value {
    json!({ "type": "string", "description": about })
}

/// The tools, with the changing ones when `change`.
pub fn list(change: bool) -> Vec<Value> {
    let path = || {
        path_schema("A path inside this place, such as drafts/post.md; empty for the place itself.")
    };
    let mut out = vec![
        tool(
            "list_folder",
            "List a folder",
            "The files and folders in a folder of this place, with sizes. With recursive, everything inside it to three levels.",
            json!({ "type": "object", "properties": { "path": path(),
                    "recursive": { "type": "boolean" } } }),
            reads(),
        ),
        tool(
            "read_file",
            "Read a file",
            "A text file's contents, at most 1 MiB. A file that is not text is described, not read.",
            json!({ "type": "object", "required": ["path"], "properties": { "path": path() } }),
            reads(),
        ),
        tool(
            "file_info",
            "File info",
            "Whether a path is a file or a folder, its size and when it last changed.",
            json!({ "type": "object", "required": ["path"], "properties": { "path": path() } }),
            reads(),
        ),
        tool(
            "search",
            "Search",
            "Files whose name or text holds the words, case aside, with the lines that match: at most 50 matches.",
            json!({ "type": "object", "required": ["query"], "properties": {
                    "query": { "type": "string" }, "path": path() } }),
            reads(),
        ),
    ];
    if change {
        let text = || json!({ "type": "string", "description": "The file's whole text." });
        out.extend([
            tool(
                "create_file",
                "Create a file",
                "Writes a new text file; refused if one is there already.",
                json!({ "type": "object", "required": ["path", "text"],
                        "properties": { "path": path(), "text": text() } }),
                writes(false),
            ),
            tool(
                "replace_file",
                "Replace a file",
                "Writes a text file whole, replacing what was there.",
                json!({ "type": "object", "required": ["path", "text"],
                        "properties": { "path": path(), "text": text() } }),
                writes(true),
            ),
            tool(
                "edit_file",
                "Edit a file",
                "Replaces one passage of a text file: find must occur in it exactly once.",
                json!({ "type": "object", "required": ["path", "find", "replace"],
                        "properties": { "path": path(), "find": { "type": "string" },
                                        "replace": { "type": "string" } } }),
                writes(true),
            ),
            tool(
                "make_folder",
                "Make a folder",
                "Makes a folder, and any folder it is in.",
                json!({ "type": "object", "required": ["path"], "properties": { "path": path() } }),
                writes(false),
            ),
            tool(
                "move",
                "Move or rename",
                "Moves a file or folder to a path where nothing is.",
                json!({ "type": "object", "required": ["from", "to"],
                        "properties": { "from": path(), "to": path() } }),
                writes(true),
            ),
        ]);
    }
    out
}

/// Whether `name` changes files.
pub fn changes(name: &str) -> bool {
    matches!(
        name,
        "create_file" | "replace_file" | "edit_file" | "make_folder" | "move"
    )
}

/// Calls tool `name`: its answer's text, or why not.
pub async fn call<B: Backend>(
    b: &B,
    change: bool,
    name: &str,
    args: &Value,
) -> Result<String, String> {
    if changes(name) && !change {
        return Err(format!("{name}: this place may only be read"));
    }
    let path = |key: &str| Rel::parse(args[key].as_str().unwrap_or(""));
    let text = |key: &str| {
        args[key]
            .as_str()
            .map(String::from)
            .ok_or_else(|| format!("{name} needs {key}"))
    };
    let e = |e: crate::backend::Error| e.to_string();
    match name {
        "list_folder" => {
            let p = path("path")?;
            if args["recursive"] == true {
                tree(b, &p).await
            } else {
                let (entries, more) = b.list(&p, MAX_LIST).await.map_err(e)?;
                Ok(listing(&entries, more, MAX_LIST))
            }
        }
        "read_file" => {
            let p = path("path")?;
            let (bytes, more) = b.read(&p, MAX_FILE).await.map_err(e)?;
            match String::from_utf8(bytes) {
                Ok(t) if more => Ok(format!("{t}\n[only the first 1 MiB of {p} is shown]")),
                Ok(t) => Ok(t),
                Err(_) => {
                    let size = b.info(&p).await.map_err(e)?.size.unwrap_or(0);
                    Ok(format!(
                        "{p} is not a text file ({}), so it is not read",
                        size_words(size)
                    ))
                }
            }
        }
        "file_info" => {
            let i = b.info(&path("path")?).await.map_err(e)?;
            Ok(info_words(&i))
        }
        "search" => search(b, &path("path")?, &text("query")?).await,
        "create_file" | "replace_file" => {
            let t = text("text")?;
            if t.len() > MAX_FILE {
                return Err("a file written is at most 1 MiB".into());
            }
            let p = path("path")?;
            b.write(&p, t.as_bytes(), name == "replace_file")
                .await
                .map_err(e)?;
            Ok(format!(
                "{} {p}",
                if name == "create_file" {
                    "Created"
                } else {
                    "Replaced"
                }
            ))
        }
        "edit_file" => {
            let p = path("path")?;
            let (find, with) = (text("find")?, text("replace")?);
            if find.is_empty() {
                return Err("find is the passage to replace; it cannot be empty".into());
            }
            let (bytes, more) = b.read(&p, MAX_FILE).await.map_err(e)?;
            if more {
                return Err(format!("{p} is over 1 MiB, so it is not edited"));
            }
            let t = String::from_utf8(bytes).map_err(|_| format!("{p} is not a text file"))?;
            match t.matches(&find).count() {
                1 => {}
                0 => return Err(format!("{p} does not hold the passage to find")),
                n => return Err(format!("{p} holds the passage {n} times; give more of it")),
            }
            let edited = t.replacen(&find, &with, 1);
            if edited.len() > MAX_FILE {
                return Err("a file written is at most 1 MiB".into());
            }
            b.write(&p, edited.as_bytes(), true).await.map_err(e)?;
            Ok(format!("Edited {p}"))
        }
        "make_folder" => {
            let p = path("path")?;
            b.make_folder(&p).await.map_err(e)?;
            Ok(format!("Made {p}"))
        }
        "move" => {
            let (from, to) = (path("from")?, path("to")?);
            b.rename(&from, &to).await.map_err(e)?;
            Ok(format!("Moved {from} to {to}"))
        }
        other => Err(format!("no tool {other}")),
    }
}

/// Everything inside `top`, three levels down, at most `MAX_LIST`.
async fn tree<B: Backend>(b: &B, top: &Rel) -> Result<String, String> {
    let mut out = Vec::new();
    let mut more = false;
    let mut folders = vec![(top.clone(), 0usize)];
    while let Some((folder, depth)) = folders.pop() {
        let room = MAX_LIST - out.len();
        let (entries, cut) = b.list(&folder, room).await.map_err(|e| e.to_string())?;
        more |= cut;
        for entry in entries.into_iter().rev() {
            if entry.kind == Kind::Folder && depth + 1 < MAX_DEPTH {
                folders.push((entry.path.clone(), depth + 1));
            }
            out.push(entry);
        }
        if out.len() >= MAX_LIST {
            more = true;
            break;
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(listing(&out, more, MAX_LIST))
}

/// Files under `top` whose name or text holds `query`.
async fn search<B: Backend>(b: &B, top: &Rel, query: &str) -> Result<String, String> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Err("search needs words to look for".into());
    }
    let mut hits: Vec<String> = Vec::new();
    let mut read = 0;
    let mut cut = false;
    let mut folders = vec![top.clone()];
    'walk: while let Some(folder) = folders.pop() {
        let (entries, _) = b.list(&folder, MAX_LIST).await.map_err(|e| e.to_string())?;
        for entry in entries {
            let name = entry.path.name().unwrap_or("").to_string();
            // Hidden folders, such as .git, are not searched.
            if entry.kind == Kind::Folder {
                if !name.starts_with('.') {
                    folders.push(entry.path.clone());
                }
                if name.to_lowercase().contains(&q) {
                    hits.push(format!("{}/ (its name)", entry.path));
                }
                continue;
            }
            if name.to_lowercase().contains(&q) {
                hits.push(format!("{} (its name)", entry.path));
            }
            if read == MAX_SEARCHED {
                cut = true;
                break 'walk;
            }
            read += 1;
            let Ok((bytes, _)) = b.read(&entry.path, MAX_FILE).await else {
                continue;
            };
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            for (i, line) in text.lines().enumerate() {
                if line.to_lowercase().contains(&q) {
                    let shown: String = line.trim().chars().take(200).collect();
                    hits.push(format!("{}:{}: {shown}", entry.path, i + 1));
                    if hits.len() >= MAX_MATCHES {
                        cut = true;
                        break 'walk;
                    }
                }
            }
        }
    }
    if hits.is_empty() {
        return Ok(format!("Nothing under {top} holds \"{query}\"."));
    }
    hits.truncate(MAX_MATCHES);
    let mut s = hits.join("\n");
    if cut {
        s.push_str(&format!(
            "\n[search stopped at {MAX_MATCHES} matches or {MAX_SEARCHED} files: narrow it with path or more words]"
        ));
    }
    Ok(s)
}

fn listing(entries: &[Entry], more: bool, max: usize) -> String {
    if entries.is_empty() {
        return "The folder is empty.".into();
    }
    let mut lines: Vec<String> = entries
        .iter()
        .map(|e| match e.kind {
            Kind::Folder => format!("{}/", e.path),
            Kind::File => format!("{}  {}", e.path, size_words(e.size.unwrap_or(0))),
        })
        .collect();
    if more {
        lines.push(format!("[only the first {max} are shown]"));
    }
    lines.join("\n")
}

fn info_words(i: &Entry) -> String {
    let what = match i.kind {
        Kind::Folder => "a folder".to_string(),
        Kind::File => format!("a file of {}", size_words(i.size.unwrap_or(0))),
    };
    match i.modified {
        Some(t) => format!(
            "{} is {what}, last changed at {t} (seconds since 1970)",
            i.path
        ),
        None => format!("{} is {what}", i.path),
    }
}

/// A size in bytes, in the unit a person would say.
pub fn size_words(n: u64) -> String {
    const K: f64 = 1024.0;
    let f = n as f64;
    if f < K {
        format!("{n} bytes")
    } else if f < K * K {
        format!("{:.1} KB", f / K)
    } else if f < K * K * K {
        format!("{:.1} MB", f / K / K)
    } else {
        format!("{:.1} GB", f / K / K / K)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::Local;

    fn place(name: &str) -> (std::path::PathBuf, Local) {
        let p = std::env::temp_dir().join(format!("agent-fs-tools-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join("drafts/old")).unwrap();
        std::fs::create_dir_all(p.join(".git")).unwrap();
        std::fs::write(p.join("guide.md"), "Brand guide\nThe logo is orange.\n").unwrap();
        std::fs::write(p.join("drafts/post.md"), "Launch post\nOur logo, again.\n").unwrap();
        std::fs::write(p.join(".git/config"), "logo in a hidden folder").unwrap();
        std::fs::write(p.join("logo.png"), [0x89u8, 0x50, 0x4e, 0x47, 0xff, 0xfe]).unwrap();
        let l = Local::new(&p).unwrap();
        (p, l)
    }

    #[test]
    fn reading_tools_only_unless_the_place_may_change() {
        let names = |change| -> Vec<String> {
            list(change)
                .iter()
                .map(|t| t["name"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(
            names(false),
            ["list_folder", "read_file", "file_info", "search"]
        );
        assert_eq!(names(true).len(), 9);
        for t in list(true) {
            let n = t["name"].as_str().unwrap();
            let h = &t["annotations"];
            assert_eq!(h["readOnlyHint"] == true, !changes(n), "{n}");
            let destructive = matches!(n, "replace_file" | "edit_file" | "move");
            assert_eq!(h["destructiveHint"] == true, destructive, "{n}");
        }
    }

    #[tokio::test]
    async fn the_tools_answer_in_words() {
        let (_, l) = place("words");
        let call = |n: &'static str, a: Value| {
            let l = l.clone();
            async move { call(&l, false, n, &a).await }
        };
        assert_eq!(
            call("read_file", json!({ "path": "guide.md" }))
                .await
                .unwrap(),
            "Brand guide\nThe logo is orange.\n"
        );
        let binary = call("read_file", json!({ "path": "logo.png" }))
            .await
            .unwrap();
        assert!(binary.contains("not a text file (6 bytes)"), "{binary}");
        let top = call("list_folder", json!({})).await.unwrap();
        assert_eq!(top, ".git/\ndrafts/\nguide.md  32 bytes\nlogo.png  6 bytes");
        let all = call(
            "list_folder",
            json!({ "path": "drafts", "recursive": true }),
        )
        .await
        .unwrap();
        assert_eq!(all, "drafts/old/\ndrafts/post.md  29 bytes");
        let found = call("search", json!({ "query": "LOGO" })).await.unwrap();
        assert_eq!(
            found,
            "guide.md:2: The logo is orange.\nlogo.png (its name)\ndrafts/post.md:2: Our logo, again.",
            "hidden folders are not searched"
        );
        assert!(!found.contains(".git"));
        let refused = call("create_file", json!({ "path": "x.md", "text": "x" }))
            .await
            .unwrap_err();
        assert!(refused.contains("may only be read"), "{refused}");
        let outside = call("read_file", json!({ "path": "../etc/passwd" }))
            .await
            .unwrap_err();
        assert!(outside.contains(". or .."), "{outside}");
    }

    #[tokio::test]
    async fn a_place_that_may_change_is_edited_once_and_exactly() {
        let (p, l) = place("edit");
        let call = |n: &'static str, a: Value| {
            let l = l.clone();
            async move { call(&l, true, n, &a).await }
        };
        call(
            "create_file",
            json!({ "path": "drafts/new.md", "text": "a b a" }),
        )
        .await
        .unwrap();
        let twice = call(
            "edit_file",
            json!({ "path": "drafts/new.md", "find": "a", "replace": "c" }),
        )
        .await
        .unwrap_err();
        assert!(twice.contains("2 times"), "{twice}");
        call(
            "edit_file",
            json!({ "path": "drafts/new.md", "find": "a b", "replace": "c b" }),
        )
        .await
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(p.join("drafts/new.md")).unwrap(),
            "c b a"
        );
        call(
            "move",
            json!({ "from": "drafts/new.md", "to": "drafts/old/new.md" }),
        )
        .await
        .unwrap();
        assert!(p.join("drafts/old/new.md").is_file());
        assert_eq!(size_words(1536), "1.5 KB");
    }
}
