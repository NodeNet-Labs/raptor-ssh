//! Talking to SSH agents (password managers) over their Unix sockets.
//!
//! - [`SshKey`]: a public key as reported by an agent, with its fingerprint.
//! - [`AgentSocket`]: a named agent socket that can be probed and queried.

mod key;
mod protocol;
#[cfg(unix)]
mod socket;

pub use key::SshKey;
#[cfg(unix)]
pub use socket::AgentSocket;
