//! Credentials for AI agents that never hold them.
//!
//! An agent that acts in the world needs credentials: an API key, an app
//! password, a token. If the agent holds them, anything that can steer the
//! agent, such as a prompt injection in a web page it reads, can steer them
//! out. agent-coffer keeps credentials outside the agent:
//!
//! - A [`Store`] holds the secrets at rest. [`FileStore`] is a plain file
//!   only its owner can read, for development and a single machine.
//!   `GoogleStore`, with the `google` feature, reads Google Cloud Secret
//!   Manager; `KeychainStore`, with the `keychain` feature on macOS, the
//!   Keychain.
//! - A [`Grant`] says that one holder (a run of an agent, chosen by the
//!   application) may use one secret through one tool, for one purpose,
//!   for a short time. Grants live in the application's Postgres.
//! - [`Coffer::redeem`] is called by the application's tool code, outside
//!   the agent's sandbox, when the tool runs. It checks for a live grant,
//!   counts the use and reads the secret. The agent gets the tool's
//!   result, never the secret.
//! - Revoking is one call per grant, per holder or for everything.
//!
//! The schema is installed with [`schema::migrate`] in the application's
//! migration step, and [`schema::grant_sql`] gives the application's role
//! what it needs.

mod error;
mod file;
#[cfg(feature = "google")]
mod google;
mod grants;
#[cfg(all(feature = "keychain", target_os = "macos"))]
mod keychain;
pub mod schema;
mod secret;
mod store;

pub use error::Error;
pub use file::FileStore;
#[cfg(feature = "google")]
pub use google::{Credentials, Endpoints, GoogleStore};
pub use grants::{Coffer, Grant, GrantRequest, MAX_TTL};
#[cfg(all(feature = "keychain", target_os = "macos"))]
pub use keychain::KeychainStore;
pub use secret::Secret;
pub use store::{Store, valid_name};
