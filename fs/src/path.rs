//! A path inside a place (RFC 0001, Paths): parts joined by `/`, never
//! from `/`, never `.` or `..`, never empty, never with a NUL, so no tool
//! can name anything outside the place it was given.

use std::fmt;

/// A checked path inside a place; empty for the place itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rel {
    parts: Vec<String>,
}

impl Rel {
    /// The place itself.
    pub fn root() -> Rel {
        Rel::default()
    }

    /// `text` as a path inside the place. `""`, `.` and `/` alone mean the
    /// place itself; a trailing `/` is allowed.
    pub fn parse(text: &str) -> Result<Rel, String> {
        let t = text.trim();
        if t.contains('\0') {
            return Err("a path cannot hold a NUL".into());
        }
        if t.is_empty() || t == "." || t == "/" {
            return Ok(Rel::root());
        }
        if t.starts_with('/') || t.starts_with('~') || t.contains('\\') {
            return Err(format!(
                "{t} is not a path inside this place: give it as folder/file.md, not from / or ~"
            ));
        }
        let mut parts = Vec::new();
        for p in t.trim_end_matches('/').split('/') {
            match p {
                "" => return Err(format!("{t} has an empty part")),
                "." | ".." => return Err(format!("{t} cannot use . or .. as a part")),
                p => parts.push(p.to_string()),
            }
        }
        Ok(Rel { parts })
    }

    pub fn is_root(&self) -> bool {
        self.parts.is_empty()
    }

    pub fn parts(&self) -> &[String] {
        &self.parts
    }

    /// Its last part, the file's or folder's own name.
    pub fn name(&self) -> Option<&str> {
        self.parts.last().map(String::as_str)
    }

    /// The folder it is in.
    pub fn parent(&self) -> Option<Rel> {
        if self.parts.is_empty() {
            return None;
        }
        Some(Rel {
            parts: self.parts[..self.parts.len() - 1].to_vec(),
        })
    }

    /// `name` inside it; `name` is one part, as a listing gives it.
    pub fn child(&self, name: &str) -> Result<Rel, String> {
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
            return Err(format!("{name:?} is not a name"));
        }
        let mut parts = self.parts.clone();
        parts.push(name.to_string());
        Ok(Rel { parts })
    }
}

impl fmt::Display for Rel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.parts.is_empty() {
            f.write_str(".")
        } else {
            f.write_str(&self.parts.join("/"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_stays_inside_its_place() {
        assert_eq!(
            Rel::parse("drafts/post.md").unwrap().to_string(),
            "drafts/post.md"
        );
        assert_eq!(Rel::parse("drafts/").unwrap().to_string(), "drafts");
        for root in ["", ".", "/", "  "] {
            assert!(Rel::parse(root).unwrap().is_root(), "{root:?}");
        }
        for bad in [
            "/etc/passwd",
            "~/secrets",
            "../up",
            "a/../../b",
            "a/./b",
            "a//b",
            "a\\b",
            "a\0b",
        ] {
            assert!(Rel::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_child_is_one_name() {
        let d = Rel::parse("drafts").unwrap();
        assert_eq!(d.child("post.md").unwrap().to_string(), "drafts/post.md");
        assert!(d.child("../x").is_err());
        assert!(d.child("..").is_err());
        assert_eq!(
            Rel::parse("a/b").unwrap().parent().unwrap().to_string(),
            "a"
        );
        assert_eq!(Rel::root().parent(), None);
    }
}
