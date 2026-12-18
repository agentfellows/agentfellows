//! agent-armory: connectors as data.
//!
//! A connector is a manifest file: the hosts it reaches, its settings, and
//! each action's request, paging and answer. A provider file says how the
//! service is signed in to. One engine runs any action of a checked
//! manifest, borrowing the connection's key for that one call; the key is
//! put on the request by the transport alone, so no manifest can send it
//! anywhere else. The built-in catalogue is compiled in.

pub mod catalog;
pub mod directory;
pub mod draft;
mod email;
pub mod engine;
pub mod input;
pub mod manifest;
pub mod mcp;
pub mod net;
pub mod oauth;
pub mod pieces;
pub mod program;
pub mod proxy;
pub mod recording;
pub mod stand_in;
pub mod template;

pub use engine::{Engine, Http};
pub use manifest::{Level, Manifest, Provider};
