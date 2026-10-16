//! agent-herald: notices from agent systems to the people they work for.
//!
//! Nothing here can be used yet. The design is in `docs/decisions` and
//! `docs/rfcs/0001-first-version.md`: the application writes a notice into
//! an outbox in its own transaction (ADR 0002), and agent-herald delivers
//! it through channels behind one trait, ntfy first (ADR 0003).
