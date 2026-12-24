//! The `/v1` route handlers, one module for each area of the API. `router`
//! in `lib.rs` lists the routes and names the handler of each.

pub(crate) mod agents;
pub(crate) mod budgets;
pub(crate) mod connection_sign_in;
pub(crate) mod connectors;
pub(crate) mod escalations;
pub(crate) mod events;
pub(crate) mod files;
pub(crate) mod health;
pub(crate) mod mcp_servers;
pub(crate) mod memory;
pub(crate) mod notices;
pub(crate) mod org;
pub(crate) mod people;
pub(crate) mod project;
pub(crate) mod proposals;
pub(crate) mod rooms;
pub(crate) mod runs;
pub(crate) mod scheduling;
pub(crate) mod settings;
pub(crate) mod skills;
