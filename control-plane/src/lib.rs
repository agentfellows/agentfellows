//! The runtime of an agent system, as a library an application builds on.
//! Its parts so far: the audit log, one tamper-evident hash chain for each
//! company the application serves (`audit`); the ledger of what agents
//! spend (`ledger`); and each run's tool calls, the history its guardrails
//! check (`guardrails`). More parts follow, each a module.
//!
//! "Company" is the word the chain's hashes use for whoever owns a chain:
//! a company, a team or a project. It is part of every hash, so it stays.

pub mod audit;
mod error;
pub mod gojson;
pub mod guardrails;
pub mod ledger;
pub mod time;

pub use error::Error;
