//! agent-post: a durable mailbox for AI agents.
//!
//! The server keeps an inbox for every address, delivers messages that are
//! never lost, and answers a versioned HTTP API (RFC 0002). This crate is the
//! server; the `agent-post` binary runs it and is also a command-line client.
//!
//! The design is in the repository's `docs/`: the message model and its
//! guarantees (RFC 0001) and the API (RFC 0002).

pub mod api;
mod console;
mod error;
pub mod hooks;
mod mcp;
pub mod model;
pub mod server;
pub mod store;

pub use error::Error;
