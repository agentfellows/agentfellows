//! A folder on this machine as a place (RFC 0001, step 1). Every path is
//! resolved, links included, and refused when it ends outside the folder,
//! so a link inside it that points elsewhere reaches nothing.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::backend::{Backend, Entry, Error, Kind};
use crate::path::Rel;

/// A folder, by the path the system resolves it to.
#[derive(Clone, Debug)]
pub struct Local {
    root: PathBuf,
}

impl Local {
    /// The folder at `root`, which must exist.
    pub fn new(root: &Path) -> Result<Local, String> {
        let root = std::fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
        if !root.is_dir() {
            return Err(format!("{} is not a folder", root.display()));
        }
        Ok(Local { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn joined(&self, path: &Rel) -> PathBuf {
        path.parts()
            .iter()
            .fold(self.root.clone(), |p, part| p.join(part))
    }

    /// `path` as it exists, inside the folder.
    async fn existing(&self, path: &Rel) -> Result<PathBuf, Error> {
        let real = tokio::fs::canonicalize(self.joined(path))
            .await
            .map_err(|e| from_io(e, path))?;
        self.inside(&real, path)?;
        Ok(real)
    }

    /// `path` for something about to be made: the nearest folder above it
    /// that exists is inside the folder, and `path` itself does not lead
    /// anywhere through a link.
    async fn to_make(&self, path: &Rel) -> Result<PathBuf, Error> {
        let mut existing = Rel::root();
        for part in path.parts() {
            let next = existing.child(part).map_err(Error::Refused)?;
            match tokio::fs::symlink_metadata(self.joined(&next)).await {
                Ok(_) => existing = next,
                Err(_) => break,
            }
        }
        let real = tokio::fs::canonicalize(self.joined(&existing))
            .await
            .map_err(|e| from_io(e, &existing))?;
        self.inside(&real, path)?;
        let rest = &path.parts()[existing.parts().len()..];
        Ok(rest.iter().fold(real, |p, part| p.join(part)))
    }

    fn inside(&self, real: &Path, path: &Rel) -> Result<(), Error> {
        if real.starts_with(&self.root) {
            Ok(())
        } else {
            Err(Error::Refused(format!(
                "{path} leads outside this place, through a link"
            )))
        }
    }

    fn entry_of(path: Rel, meta: &std::fs::Metadata) -> Entry {
        let folder = meta.is_dir();
        Entry {
            path,
            kind: if folder { Kind::Folder } else { Kind::File },
            size: (!folder).then_some(meta.len()),
            modified: meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs()),
        }
    }
}

/// Refuses what is not a plain file. Opening a named pipe would wait for
/// another program, perhaps for ever.
async fn a_file(real: &Path, path: &Rel) -> Result<(), Error> {
    let meta = tokio::fs::metadata(real)
        .await
        .map_err(|e| from_io(e, path))?;
    if meta.is_dir() {
        return Err(Error::Refused(format!("{path} is a folder, not a file")));
    }
    if !meta.is_file() {
        return Err(Error::Refused(format!("{path} is not a plain file")));
    }
    Ok(())
}

fn from_io(e: std::io::Error, path: &Rel) -> Error {
    match e.kind() {
        ErrorKind::NotFound => Error::NotFound(path.to_string()),
        ErrorKind::AlreadyExists => Error::Exists(path.to_string()),
        ErrorKind::PermissionDenied => Error::Refused(format!("{path}: not permitted")),
        _ => Error::Other(format!("{path}: {e}")),
    }
}

impl Backend for Local {
    async fn list(&self, path: &Rel, max: usize) -> Result<(Vec<Entry>, bool), Error> {
        let dir = self.existing(path).await?;
        let mut read = tokio::fs::read_dir(&dir)
            .await
            .map_err(|e| from_io(e, path))?;
        let mut names = Vec::new();
        while let Some(e) = read.next_entry().await.map_err(|e| from_io(e, path))? {
            if let Some(name) = e.file_name().to_str() {
                names.push(name.to_string());
            }
        }
        names.sort();
        let mut out = Vec::new();
        let mut more = false;
        for name in names {
            let Ok(child) = path.child(&name) else {
                continue;
            };
            // A link leading outside, or one that leads nowhere, is left out.
            let Ok(real) = self.existing(&child).await else {
                continue;
            };
            let Ok(meta) = tokio::fs::metadata(&real).await else {
                continue;
            };
            if out.len() == max {
                more = true;
                break;
            }
            out.push(Local::entry_of(child, &meta));
        }
        Ok((out, more))
    }

    async fn info(&self, path: &Rel) -> Result<Entry, Error> {
        let real = self.existing(path).await?;
        let meta = tokio::fs::metadata(&real)
            .await
            .map_err(|e| from_io(e, path))?;
        Ok(Local::entry_of(path.clone(), &meta))
    }

    async fn read(&self, path: &Rel, max: usize) -> Result<(Vec<u8>, bool), Error> {
        let real = self.existing(path).await?;
        a_file(&real, path).await?;
        let file = tokio::fs::File::open(&real)
            .await
            .map_err(|e| from_io(e, path))?;
        let mut bytes = Vec::new();
        file.take(max as u64 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|e| from_io(e, path))?;
        let more = bytes.len() > max;
        bytes.truncate(max);
        Ok((bytes, more))
    }

    async fn write(&self, path: &Rel, bytes: &[u8], replace: bool) -> Result<(), Error> {
        if path.is_root() {
            return Err(Error::Refused("the place itself is not a file".into()));
        }
        let target = if replace {
            match self.existing(path).await {
                Ok(real) => {
                    a_file(&real, path).await?;
                    real
                }
                Err(Error::NotFound(_)) => self.to_make(path).await?,
                Err(e) => return Err(e),
            }
        } else {
            self.to_make(path).await?
        };
        if let Some(parent) = target.parent()
            && !parent.is_dir()
        {
            return Err(Error::NotFound(
                path.parent().unwrap_or_default().to_string(),
            ));
        }
        let mut options = tokio::fs::OpenOptions::new();
        options.write(true);
        if replace {
            options.create(true).truncate(true);
        } else {
            options.create_new(true);
        }
        let mut file = options.open(&target).await.map_err(|e| from_io(e, path))?;
        file.write_all(bytes).await.map_err(|e| from_io(e, path))?;
        file.flush().await.map_err(|e| from_io(e, path))
    }

    async fn make_folder(&self, path: &Rel) -> Result<(), Error> {
        let target = self.to_make(path).await?;
        tokio::fs::create_dir_all(&target)
            .await
            .map_err(|e| from_io(e, path))
    }

    async fn rename(&self, from: &Rel, to: &Rel) -> Result<(), Error> {
        if from.is_root() || to.is_root() {
            return Err(Error::Refused("the place itself cannot be moved".into()));
        }
        // The link itself moves, not what it points to.
        let source = match from.parent() {
            Some(parent) => self
                .existing(&parent)
                .await?
                .join(from.name().unwrap_or_default()),
            None => return Err(Error::Refused("the place itself cannot be moved".into())),
        };
        tokio::fs::symlink_metadata(&source)
            .await
            .map_err(|e| from_io(e, from))?;
        let target = self.to_make(to).await?;
        if tokio::fs::symlink_metadata(&target).await.is_ok() {
            return Err(Error::Exists(to.to_string()));
        }
        tokio::fs::rename(&source, &target)
            .await
            .map_err(|e| from_io(e, from))
    }

    async fn remove(&self, path: &Rel) -> Result<(), Error> {
        let (Some(parent), Some(name)) = (path.parent(), path.name()) else {
            return Err(Error::Refused("the place itself cannot be removed".into()));
        };
        let target = self.existing(&parent).await?.join(name);
        // `symlink_metadata` describes a link itself. A link is removed and
        // what it points to stays, as `remove_dir_all` does with the links
        // it finds inside.
        let meta = tokio::fs::symlink_metadata(&target)
            .await
            .map_err(|e| from_io(e, path))?;
        let removed = if meta.is_dir() {
            tokio::fs::remove_dir_all(&target).await
        } else {
            tokio::fs::remove_file(&target).await
        };
        removed.map_err(|e| from_io(e, path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(name: &str) -> (PathBuf, Local) {
        let p = std::env::temp_dir().join(format!("agent-fs-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join("place/drafts")).unwrap();
        std::fs::write(p.join("place/logo.txt"), "the logo").unwrap();
        std::fs::write(p.join("outside.txt"), "kept").unwrap();
        let local = Local::new(&p.join("place")).unwrap();
        (p, local)
    }

    fn rel(s: &str) -> Rel {
        Rel::parse(s).unwrap()
    }

    #[tokio::test]
    async fn a_folder_is_read_and_listed() {
        let (_, l) = place("read");
        let (bytes, more) = l.read(&rel("logo.txt"), 100).await.unwrap();
        assert_eq!((bytes.as_slice(), more), (&b"the logo"[..], false));
        let (bytes, more) = l.read(&rel("logo.txt"), 3).await.unwrap();
        assert_eq!((bytes.as_slice(), more), (&b"the"[..], true));
        let (entries, more) = l.list(&Rel::root(), 10).await.unwrap();
        let names: Vec<String> = entries.iter().map(|e| e.path.to_string()).collect();
        assert_eq!(
            (names, more),
            (vec!["drafts".into(), "logo.txt".into()], false)
        );
        assert_eq!(entries[0].kind, Kind::Folder);
        assert_eq!(entries[1].size, Some(8));
        let (_, more) = l.list(&Rel::root(), 1).await.unwrap();
        assert!(more);
        assert_eq!(
            l.read(&rel("missing.txt"), 10).await,
            Err(Error::NotFound("missing.txt".into()))
        );
    }

    #[tokio::test]
    async fn a_link_leading_outside_reaches_nothing() {
        let (p, l) = place("links");
        std::os::unix::fs::symlink(p.join("outside.txt"), p.join("place/escape.txt")).unwrap();
        std::os::unix::fs::symlink(&p, p.join("place/up")).unwrap();
        std::os::unix::fs::symlink(p.join("place/logo.txt"), p.join("place/same.txt")).unwrap();
        for bad in ["escape.txt", "up/outside.txt"] {
            let e = l.read(&rel(bad), 100).await.unwrap_err();
            assert!(matches!(e, Error::Refused(_)), "{bad}: {e:?}");
        }
        let e = l.write(&rel("up/new.txt"), b"x", false).await.unwrap_err();
        assert!(matches!(e, Error::Refused(_)), "{e:?}");
        assert!(!p.join("new.txt").exists());
        let e = l.write(&rel("escape.txt"), b"x", true).await.unwrap_err();
        assert!(matches!(e, Error::Refused(_)), "{e:?}");
        assert_eq!(
            std::fs::read_to_string(p.join("outside.txt")).unwrap(),
            "kept"
        );
        // A link within the folder is followed.
        assert_eq!(l.read(&rel("same.txt"), 100).await.unwrap().0, b"the logo");
        let (entries, _) = l.list(&Rel::root(), 10).await.unwrap();
        let names: Vec<String> = entries.iter().map(|e| e.path.to_string()).collect();
        assert_eq!(names, ["drafts", "logo.txt", "same.txt"]);
    }

    #[tokio::test]
    async fn a_pipe_is_refused_without_waiting() {
        let (p, l) = place("pipe");
        let made = std::process::Command::new("mkfifo")
            .arg(p.join("place/pipe"))
            .status()
            .unwrap();
        assert!(made.success());
        let wait = std::time::Duration::from_secs(5);
        let path = rel("pipe");
        let read = tokio::time::timeout(wait, l.read(&path, 10)).await;
        assert!(matches!(read, Ok(Err(Error::Refused(_)))), "{read:?}");
        let write = tokio::time::timeout(wait, l.write(&path, b"x", true)).await;
        assert!(matches!(write, Ok(Err(Error::Refused(_)))), "{write:?}");
    }

    #[tokio::test]
    async fn files_are_made_replaced_and_moved() {
        let (p, l) = place("write");
        l.write(&rel("drafts/post.md"), b"one", false)
            .await
            .unwrap();
        assert_eq!(
            l.write(&rel("drafts/post.md"), b"two", false).await,
            Err(Error::Exists("drafts/post.md".into()))
        );
        l.write(&rel("drafts/post.md"), b"two", true).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(p.join("place/drafts/post.md")).unwrap(),
            "two"
        );
        assert!(matches!(
            l.write(&rel("nowhere/post.md"), b"x", false).await,
            Err(Error::NotFound(_))
        ));
        l.make_folder(&rel("archive/2026")).await.unwrap();
        l.rename(&rel("drafts/post.md"), &rel("archive/2026/post.md"))
            .await
            .unwrap();
        assert!(p.join("place/archive/2026/post.md").is_file());
        assert_eq!(
            l.rename(&rel("logo.txt"), &rel("archive")).await,
            Err(Error::Exists("archive".into()))
        );
    }

    #[tokio::test]
    async fn a_folder_is_removed_and_what_its_links_point_to_stays() {
        let (p, l) = place("remove");
        l.make_folder(&rel("drafts/2026")).await.unwrap();
        l.write(&rel("drafts/2026/post.md"), b"one", false)
            .await
            .unwrap();
        std::os::unix::fs::symlink(&p, p.join("place/drafts/up")).unwrap();
        std::os::unix::fs::symlink(p.join("place/drafts"), p.join("place/link")).unwrap();

        // Through a link that leads outside, nothing is reached.
        let e = l.remove(&rel("drafts/up/outside.txt")).await.unwrap_err();
        assert!(matches!(e, Error::Refused(_)), "{e:?}");
        // A link goes alone.
        l.remove(&rel("link")).await.unwrap();
        assert!(p.join("place/drafts/2026/post.md").is_file());

        l.remove(&rel("drafts")).await.unwrap();
        assert!(!p.join("place/drafts").exists());
        assert!(p.join("outside.txt").is_file());
        l.remove(&rel("logo.txt")).await.unwrap();
        assert_eq!(
            l.remove(&rel("logo.txt")).await,
            Err(Error::NotFound("logo.txt".into()))
        );
        assert!(matches!(
            l.remove(&Rel::root()).await,
            Err(Error::Refused(_))
        ));
    }
}
