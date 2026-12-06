//! Talking to SSH agents (password managers) over their Unix sockets.
//!
//! - [`SshKey`]: a public key as reported by an agent, with its fingerprint.
//! - [`fetch_keys`]: ask the agent at a socket path for its public keys.

mod key;
mod protocol;
#[cfg(unix)]
mod socket;

pub use key::SshKey;
#[cfg(unix)]
pub use socket::fetch_keys;
