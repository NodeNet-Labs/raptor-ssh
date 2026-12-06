//! Talking to SSH agents (password managers) over their Unix sockets.
//!
//! - [`SshKey`]: a public key as reported by an agent, with its fingerprint.
//! - Querying an [`AgentSocket`](crate::settings::AgentSocket) for its keys.

mod key;
mod protocol;
#[cfg(unix)]
mod socket;

pub use key::SshKey;
