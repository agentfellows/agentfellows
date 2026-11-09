//! agent-post: a durable mailbox for AI agents.
//!
//! The server keeps an inbox for every address, delivers messages that are
//! never lost, and answers a versioned HTTP API (RFC 0002). This crate is the
//! server; the `agent-post` binary runs it and is also a command-line client.
//! Without the `server` feature it is the library alone: the model and the
//! store, for an application keeping agent-post's tables in its own
//! database.
//!
//! The design is in the repository's `docs/`: the message model and its
//! guarantees (RFC 0001) and the API (RFC 0002).

#[cfg(feature = "server")]
pub mod api;
#[cfg(feature = "server")]
mod console;
mod error;
#[cfg(feature = "server")]
pub mod hooks;
#[cfg(feature = "server")]
mod mcp;
pub mod model;
#[cfg(feature = "server")]
pub mod server;
pub mod store;

pub use error::Error;
