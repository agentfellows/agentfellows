//! The runtime of an agent system, as a library an application builds on:
//! the audit log, runs and their holds, agents' settings, the tool
//! gateway every call of a run goes through, connectors, memory, and the
//! services around them. Each part is a module below; the README says
//! what can be used today, and `CLAUDE.md` lists the parts.
//!
//! "Company" is the word the chain's hashes use for whoever owns a chain:
//! a company, a team or a project. It is part of every hash, so it stays.

pub mod admins;
pub mod agents;
pub mod agui;
pub mod app_events;
pub mod audit;
pub mod bluesky;
pub mod briefs;
pub mod broker;
pub mod budgets;
pub mod canvas;
pub mod canvases;
pub mod connection_events;
pub mod connectors;
pub mod conversation;
pub mod core_notes;
pub mod download;
pub mod erase;
mod error;
pub mod escalations;
pub mod events;
pub mod files;
pub mod gateway;
pub mod github;
pub mod gojson;
pub mod guardrails;
pub mod hetzner;
pub mod host_pool;
pub mod idempotency;
pub mod imports;
pub mod insights;
pub mod judge;
pub mod keys;
pub mod knowledge;
pub mod ledger;
pub mod library;
pub mod limits;
pub mod mcp;
pub mod memory;
pub mod memory_pass;
pub mod notes;
pub mod notices;
pub mod org;
pub mod outbound;
pub mod people;
pub mod plain_facts;
pub mod plugin_libraries;
pub mod plugin_scan;
pub mod plugins;
pub mod profiles;
pub mod project_connectors;
pub mod proposals;
pub mod rooms;
pub mod runs;
pub mod sandbox_hosts;
pub mod scheduler;
pub mod schedules;
pub mod schema;
pub mod secrets;
pub mod sessions;
pub mod settings;
pub mod shift_hook;
pub mod skill_library;
pub mod skills;
pub mod subagents;
pub mod tiers;
pub mod time;
pub mod timers;
pub mod upkeep;
pub mod uploads;
pub mod waits;
pub mod wake_settings;
pub mod wakes;
pub mod warm;
pub mod web;

pub use error::Error;
