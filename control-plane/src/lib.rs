//! The runtime of an agent system, as a library an application builds on.
//! Its parts so far: the audit log, one tamper-evident hash chain for each
//! company the application serves (`audit`); the ledger of what agents
//! spend (`ledger`); and each run's tool calls, the history its guardrails
//! check (`guardrails`); and clients for the outside services agents act
//! on: Bluesky (`bluesky`), the web (`web`) and GitHub (`github`); and where
//! their keys are kept, read by one program only (`secrets`); the provider
//! profiles agents run on (`profiles`) and the compute tiers that choose
//! one per task (`tiers`); and the server's own tables (`schema`), with
//! its projects and API keys (`keys`) and the people who sign in with
//! passkeys (`people`); and the organisation, grades, roles, groups and
//! members with the rules over its tree (`org`); and agents' versioned
//! settings with the project's tool catalog (`agents`); and runs, with
//! the holds pre-flight checks (`runs`) and the budgets among them
//! (`budgets`), and their sessions in agent-workspace (`sessions`); and the tool gateway every call of a run
//! goes through (`gateway`), with the calls that wait for a person
//! (`proposals`); and the connectors whose actions are tools
//! (`connectors`), done by the broker, the program that reads keys
//! (`broker`); and agents' memory between runs, through agent-lore
//! (`memory`); and the event webhook that delivers the audit chain to
//! the application (`events`). More parts follow.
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
pub mod connection_events;
pub mod connectors;
pub mod conversation;
pub mod core_notes;
pub mod download;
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
