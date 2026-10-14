//! The file store: secrets in a plain file that only its owner can read.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::{Error, Secret, Store, valid_name};

/// Secrets in a plain text file, one per line:
///
/// ```text
/// # Lines starting with # are comments.
/// support_mailbox_password = an app password
/// search_api_key = sk-...
/// ```
///
/// The file is plaintext at rest, so it suits development and a single
/// machine its owner controls. Its protection is the operating system's:
/// the store refuses a file that its group or other users can read or
/// write (`chmod 600` fixes it), and every program running as the owner
/// can still read it. Use a managed store when that is not enough.
///
/// The file is read again at every [`Store::read`], so a changed secret is
/// used from the next read on, without a restart. Unix only.
pub struct FileStore {
    path: PathBuf,
}

impl FileStore {
    pub fn new(path: impl Into<PathBuf>) -> FileStore {
        FileStore { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Checks the file as a read would, and returns the names of the
    /// secrets in it, never their values. Use it at start, to refuse to run
    /// with a file that is unsafe or malformed.
    pub async fn names(&self) -> Result<Vec<String>, Error> {
        let entries = self.load().await?;
        Ok(entries.into_iter().map(|(name, _)| name).collect())
    }

    async fn load(&self) -> Result<Vec<(String, Secret)>, Error> {
        let shown = self.path.display();
        check_private(&self.path).await?;
        // Held as a Secret, so the whole text is overwritten when dropped.
        let text = Secret::new(
            tokio::fs::read_to_string(&self.path)
                .await
                .map_err(|e| Error::Store(format!("{shown}: {e}")))?,
        );
        parse(text.expose(), &shown.to_string())
    }
}

/// Reads `name = value` lines, skipping blank lines and `#` comments. `shown`
/// names where the text came from, for messages, which give a line number
/// and never the line: it holds a secret. The Keychain store's bundle uses
/// the same text (ADR 0006).
pub(crate) fn parse(text: &str, shown: &str) -> Result<Vec<(String, Secret)>, Error> {
    let mut entries: Vec<(String, Secret)> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let at = format!("{shown}: line {}", i + 1);
        let Some((name, value)) = line.split_once('=') else {
            return Err(Error::Store(format!("{at}: expected name = value")));
        };
        let (name, value) = (name.trim(), value.trim());
        if !valid_name(name) {
            return Err(Error::Store(format!(
                "{at}: a name is 1 to 255 letters, digits, _ or -"
            )));
        }
        if value.is_empty() {
            return Err(Error::Store(format!("{at}: {name} has no value")));
        }
        if entries.iter().any(|(n, _)| n == name) {
            return Err(Error::Store(format!("{at}: {name} is set twice")));
        }
        entries.push((name.to_string(), Secret::new(value)));
    }
    Ok(entries)
}

/// Refuses a path that is not a regular file, or that its group or other
/// users can read or write: a file holding a secret is its owner's alone.
pub(crate) async fn check_private(path: &Path) -> Result<(), Error> {
    let shown = path.display();
    let meta = tokio::fs::metadata(path)
        .await
        .map_err(|e| Error::Store(format!("{shown}: {e}")))?;
    if !meta.is_file() {
        return Err(Error::Store(format!("{shown}: not a regular file")));
    }
    // The low nine bits of the mode are read, write and execute for the
    // owner, the group and everyone else. 0o077 is the group's and
    // everyone else's.
    let mode = meta.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(Error::Store(format!(
            "{shown}: other users can reach it (mode {mode:o}); run: chmod 600 {shown}"
        )));
    }
    Ok(())
}

impl Store for FileStore {
    async fn read(&self, name: &str) -> Result<Secret, Error> {
        self.load()
            .await?
            .into_iter()
            .find(|(n, _)| n == name)
            .map(|(_, secret)| secret)
            .ok_or_else(|| Error::NotFound(name.to_string()))
    }
}
