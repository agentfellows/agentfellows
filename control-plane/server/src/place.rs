//! Where a project's files are kept (RFC 0072): a folder on this machine,
//! or a bucket. The broker reads and writes either through agent-fs's
//! `Backend`, so every file feature is written once for both.

use agent_fs::{Backend, Entry, Error, Rel};

/// A project's files place.
pub enum Place {
    /// The one folder of a program connection (RFC 0020).
    Folder(agent_fs::Local),
    /// A bucket connection, with its key for this use only (RFC 0072).
    Bucket(agent_fs::S3),
}

// Each call goes to the place it is. A trait whose methods return futures
// cannot be used through `dyn`, so an enum matches on its two kinds.
impl Backend for Place {
    async fn list(&self, path: &Rel, max: usize) -> Result<(Vec<Entry>, bool), Error> {
        match self {
            Place::Folder(f) => f.list(path, max).await,
            Place::Bucket(b) => b.list(path, max).await,
        }
    }

    async fn info(&self, path: &Rel) -> Result<Entry, Error> {
        match self {
            Place::Folder(f) => f.info(path).await,
            Place::Bucket(b) => b.info(path).await,
        }
    }

    async fn read(&self, path: &Rel, max: usize) -> Result<(Vec<u8>, bool), Error> {
        match self {
            Place::Folder(f) => f.read(path, max).await,
            Place::Bucket(b) => b.read(path, max).await,
        }
    }

    async fn write(&self, path: &Rel, bytes: &[u8], replace: bool) -> Result<(), Error> {
        match self {
            Place::Folder(f) => f.write(path, bytes, replace).await,
            Place::Bucket(b) => b.write(path, bytes, replace).await,
        }
    }

    async fn make_folder(&self, path: &Rel) -> Result<(), Error> {
        match self {
            Place::Folder(f) => f.make_folder(path).await,
            Place::Bucket(b) => b.make_folder(path).await,
        }
    }

    async fn rename(&self, from: &Rel, to: &Rel) -> Result<(), Error> {
        match self {
            Place::Folder(f) => f.rename(from, to).await,
            Place::Bucket(b) => b.rename(from, to).await,
        }
    }

    async fn remove(&self, path: &Rel) -> Result<(), Error> {
        match self {
            Place::Folder(f) => f.remove(path).await,
            Place::Bucket(b) => b.remove(path).await,
        }
    }
}
