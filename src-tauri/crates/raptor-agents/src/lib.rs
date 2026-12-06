//! Talking to SSH agents (password managers) over their Unix sockets, or the named pipe
//! on Windows.
//!
//! - [`SshKey`]: a public key as reported by an agent, with its fingerprint.
//! - [`AgentSocket`]: where an agent listens, and the built-in locations.
//! - [`fetch_keys`]: ask the agent at a socket path for its public keys.
//! - [`inventory`]: which sockets to check, checking them in parallel, and the
//!   keys they hold.

pub mod inventory;
mod key;
mod locations;
mod protocol;
mod transport;

pub use key::SshKey;
pub use locations::AgentSocket;
pub use transport::fetch_keys;
