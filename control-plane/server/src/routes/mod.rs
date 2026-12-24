//! The `/v1` route handlers, one module for each area of the API. `router`
//! in `lib.rs` lists the routes and names the handler of each.

pub(crate) mod agents;
pub(crate) mod health;
pub(crate) mod org;
pub(crate) mod people;
pub(crate) mod project;
