//! Raptor SSH's core: settings are the only saved state; the ssh config and
//! `.pub` files are rendered from them, and agent sockets are rescanned on
//! demand. See ARCHITECTURE.md. Unix only (macOS and Linux).

pub mod agent;
pub mod app;
pub mod discovery;
pub mod settings;
pub mod sshconfig;
