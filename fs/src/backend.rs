//! Where the files are (RFC 0001, Two layers): one trait, a backend for
//! each kind of place. The tools are written once over it.

use std::future::Future;

use crate::path::Rel;

/// A file or a folder, as a backend describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: Rel,
    pub kind: Kind,
    /// Its size in bytes; none for a folder.
    pub size: Option<u64>,
    /// When it last changed, as seconds since 1970, when the place says.
    pub modified: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
}

/// Why a backend could not do something, in words for the agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    NotFound(String),
    Exists(String),
    /// A path the place refuses, such as one that leads outside it.
    Refused(String),
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotFound(p) => write!(f, "{p} does not exist"),
            Error::Exists(p) => write!(f, "{p} already exists"),
            Error::Refused(why) | Error::Other(why) => f.write_str(why),
        }
    }
}

/// A place files are kept.
pub trait Backend: Send + Sync {
    /// The entries of the folder `path`, at most `max`, and whether there
    /// were more.
    fn list(
        &self,
        path: &Rel,
        max: usize,
    ) -> impl Future<Output = Result<(Vec<Entry>, bool), Error>> + Send;

    /// What `path` is.
    fn info(&self, path: &Rel) -> impl Future<Output = Result<Entry, Error>> + Send;

    /// The first `max` bytes of the file `path`, and whether there were
    /// more.
    fn read(
        &self,
        path: &Rel,
        max: usize,
    ) -> impl Future<Output = Result<(Vec<u8>, bool), Error>> + Send;

    /// Writes the file `path`: a new one only, unless `replace`.
    fn write(
        &self,
        path: &Rel,
        bytes: &[u8],
        replace: bool,
    ) -> impl Future<Output = Result<(), Error>> + Send;

    /// Makes the folder `path` and any folder it is in.
    fn make_folder(&self, path: &Rel) -> impl Future<Output = Result<(), Error>> + Send;

    /// Moves `from` to `to`, which must not exist.
    fn rename(&self, from: &Rel, to: &Rel) -> impl Future<Output = Result<(), Error>> + Send;

    /// Removes the file `path`, or the folder with everything in it, for
    /// good. For the program that uses this library: no tool calls it, so
    /// no agent can. A removal cut short is finished by asking again.
    fn remove(&self, path: &Rel) -> impl Future<Output = Result<(), Error>> + Send;
}
