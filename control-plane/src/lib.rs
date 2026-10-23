//! The runtime of an agent system, as a library an application builds on.
//! Its first part is the audit log: one tamper-evident hash chain for each
//! company the application serves. More parts follow, each a module.
//!
//! "Company" is the word the chain's hashes use for whoever owns a chain:
//! a company, a team or a project. It is part of every hash, so it stays.

pub mod audit;
mod error;
pub mod gojson;
pub mod time;

pub use error::Error;
