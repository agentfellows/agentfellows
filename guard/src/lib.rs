//! Deterministic guardrails for AI agents' tool calls.
//!
//! An application describes its rules as data (a [`Policy`]), keeps the
//! calls an agent's run has made and what they returned (a [`Call`] list),
//! and asks [`Policy::check`] about each new call before it runs. The answer
//! is a [`Verdict`]: allow, with the sources the call relies on, or deny,
//! with the rule and a reason the agent can read and act on.
//!
//! No model is involved: every rule is decided by the call's arguments and
//! the run's own history, so the same call gets the same answer every time
//! (ADR 0002). The library knows nothing of runs, agents or tools beyond
//! their names; the application chooses what a run is.

mod command;
mod error;
mod numbers;
mod path;
mod policy;

pub use error::Error;
pub use policy::{Call, CommandRule, CommandVerdict, Policy, Rule, Source, Verdict};
