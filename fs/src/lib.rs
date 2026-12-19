//! agent-fs: files for AI agents (RFC 0001). One set of MCP file
//! tools, [`tools`], over any place files are kept, a [`Backend`]: a
//! folder on this machine, [`Local`], or a bucket of S3 or a store that
//! speaks its API, [`S3`]. [`serve`] speaks MCP
//! over standard input and output, as the program `fella-fs` does.
//!
//! Paths are always inside the place ([`Rel`]), so no tool can name
//! anything outside it, and a backend refuses a path that leads outside
//! through a link. Without leave to change the place, the tools that
//! would are neither listed nor done.

pub mod backend;
pub mod local;
pub mod path;
pub mod s3;
pub mod serve;
pub mod tools;

pub use backend::{Backend, Entry, Error, Kind};
pub use local::Local;
pub use path::Rel;
pub use s3::{Bucket, S3};
pub use serve::serve;
