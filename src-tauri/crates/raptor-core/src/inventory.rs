//! The agents' side of a refresh:
//! 1. [`current_targets`]: which sockets to check.
//! 2. [`fetch_all`]: query them in parallel.
//! 3. [`update`]: fold what they report into the settings. No I/O, so it is
//!    fully unit-tested.
//!
//! [`crate::view`] then builds what to show.

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::thread;

use serde::Serialize;

use crate::files::unix_now;
use crate::settings::Settings;
use raptor_agents::{AgentSocket, SshKey, fetch_keys};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SocketKind {
    /// A location a password manager uses on this OS; always checked.
    Builtin,
    /// Added by the user; can be removed.
    Custom,
    /// `$SSH_AUTH_SOCK`; never saved.
    Env,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub socket: AgentSocket,
    pub kind: SocketKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchOutcome {
    Online(Vec<SshKey>),
    /// Nothing is listening (no socket file, or a stale one).
    Offline,
    /// Something is listening but the request failed.
    Error(String),
}

/// Results of one round of socket checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub results: Vec<(Target, FetchOutcome)>,
    /// Unix seconds when the checks ran.
    pub at: u64,
}

/// A socket a key was seen on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SocketRef {
    pub name: String,
    pub path: PathBuf,
}

/// Sockets to check: the built-in locations, then the custom sockets, then
/// `$SSH_AUTH_SOCK` if enabled. Each path appears once.
fn targets(
    settings: &Settings,
    builtins: Vec<AgentSocket>,
    env: Option<AgentSocket>,
) -> Vec<Target> {
    let env = env.filter(|_| settings.prefs.include_env_socket);
    let candidates = builtins
        .into_iter()
        .map(|socket| (socket, SocketKind::Builtin))
        .chain(
            settings
                .sockets
                .iter()
                .map(|socket| (socket.clone(), SocketKind::Custom)),
        )
        .chain(env.map(|socket| (socket, SocketKind::Env)));

    let mut out: Vec<Target> = Vec::new();
    for (socket, kind) in candidates {
        if !out.iter().any(|t| t.socket.path == socket.path) {
            out.push(Target { socket, kind });
        }
    }
    out
}

/// [`targets`] with this machine's built-in locations and `$SSH_AUTH_SOCK`.
pub fn current_targets(settings: &Settings) -> Vec<Target> {
    targets(settings, AgentSocket::defaults(), AgentSocket::from_env())
}

fn fetch(socket: &AgentSocket) -> FetchOutcome {
    match fetch_keys(&socket.path) {
        Ok(keys) => FetchOutcome::Online(keys),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            FetchOutcome::Offline
        }
        Err(e) => FetchOutcome::Error(e.to_string()),
    }
}

/// Check every target in parallel; total time is bounded by the slowest one.
pub fn fetch_all(targets: Vec<Target>) -> Fetched {
    let at = unix_now();
    let outcomes: Vec<FetchOutcome> = thread::scope(|scope| {
        let handles: Vec<_> = targets
            .iter()
            .map(|target| scope.spawn(|| fetch(&target.socket)))
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| FetchOutcome::Error("socket check panicked".into()))
            })
            .collect()
    });
    Fetched {
        results: targets.into_iter().zip(outcomes).collect(),
        at,
    }
}

/// Fold fetch results into `settings`: configured keys that are online get
/// their stored key copy and `last_socket` updated. Unconfigured keys are
/// never saved. Returns whether `settings` changed, so callers only write
/// the file when needed.
pub fn update(settings: &mut Settings, fetched: &Fetched) -> bool {
    let mut changed = false;
    let live = live_keys(fetched);
    for configured in &mut settings.keys {
        let Some((key, refs)) = live
            .iter()
            .find(|(key, _)| key.fingerprint == configured.key.fingerprint)
        else {
            continue;
        };
        if configured.key != *key {
            configured.key = key.clone();
            changed = true;
        }
        let first = Some(refs[0].path.clone());
        if configured.last_socket != first {
            configured.last_socket = first;
            changed = true;
        }
    }
    changed
}

/// Live keys, de-duplicated by fingerprint, in target order. Built-in and
/// custom sockets come before `$SSH_AUTH_SOCK`, so a key's first socket is
/// one that can go into the ssh config whenever possible.
pub fn live_keys(fetched: &Fetched) -> Vec<(SshKey, Vec<SocketRef>)> {
    let mut live: Vec<(SshKey, Vec<SocketRef>)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for (target, outcome) in &fetched.results {
        let FetchOutcome::Online(keys) = outcome else {
            continue;
        };
        for key in keys {
            let here = SocketRef {
                name: target.socket.name.clone(),
                path: target.socket.path.clone(),
            };
            match index.get(&key.fingerprint) {
                Some(&i) => {
                    if !live[i].1.contains(&here) {
                        live[i].1.push(here);
                    }
                }
                None => {
                    index.insert(key.fingerprint.clone(), live.len());
                    live.push((key.clone(), vec![here]));
                }
            }
        }
    }
    live
}

/// Fixtures for the inventory and view tests.
#[cfg(test)]
pub(crate) mod testutil {
    use super::*;

    pub fn sock(name: &str, path: &str) -> AgentSocket {
        AgentSocket::new(name, path)
    }

    pub fn result(
        socket: AgentSocket,
        kind: SocketKind,
        outcome: FetchOutcome,
    ) -> (Target, FetchOutcome) {
        (Target { socket, kind }, outcome)
    }

    pub fn fetched(results: Vec<(Target, FetchOutcome)>) -> Fetched {
        Fetched {
            results,
            at: 1_700_000_000,
        }
    }

    pub fn settings_with(sockets: &[AgentSocket]) -> Settings {
        let mut s = Settings::default();
        for socket in sockets {
            s.add_socket(socket.clone()).unwrap();
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;
    use crate::settings::testutil::{config, key};
    use std::path::Path;

    fn paths(targets: &[Target]) -> Vec<(&str, SocketKind)> {
        targets
            .iter()
            .map(|t| (t.socket.path.to_str().unwrap(), t.kind))
            .collect()
    }

    #[test]
    fn targets_are_builtins_then_custom_then_env() {
        let s = settings_with(&[sock("A", "/a.sock")]);
        let t = targets(
            &s,
            vec![sock("B", "/b.sock")],
            Some(sock("SSH_AUTH_SOCK", "/env.sock")),
        );
        assert_eq!(
            paths(&t),
            vec![
                ("/b.sock", SocketKind::Builtin),
                ("/a.sock", SocketKind::Custom),
                ("/env.sock", SocketKind::Env)
            ]
        );
    }

    #[test]
    fn env_socket_respects_setting_and_dedupes() {
        let mut s = Settings::default();
        let env = || Some(sock("SSH_AUTH_SOCK", "/b.sock"));

        // Env pointing at a built-in path is checked as the built-in, so it
        // can go into the ssh config.
        assert_eq!(
            paths(&targets(&s, vec![sock("B", "/b.sock")], env())),
            vec![("/b.sock", SocketKind::Builtin)]
        );

        s.prefs.include_env_socket = false;
        assert!(targets(&s, vec![], env()).is_empty());
    }

    // ---- fetch ----

    #[test]
    fn fetch_all_keeps_target_order() {
        let t: Vec<Target> = (0..5)
            .map(|i| Target {
                socket: sock(&format!("S{i}"), &format!("/nonexistent/raptor-{i}.sock")),
                kind: SocketKind::Custom,
            })
            .collect();
        let f = fetch_all(t.clone());
        assert_eq!(
            f.results.iter().map(|(t, _)| t.clone()).collect::<Vec<_>>(),
            t
        );
        assert!(f.results.iter().all(|(_, o)| *o == FetchOutcome::Offline));
    }

    // ---- merge ----

    // ---- merge ----

    #[test]
    fn online_configured_keys_update_their_copy() {
        let mut s = settings_with(&[sock("A", "/a.sock"), sock("B", "/b.sock")]);
        s.configure_key(
            key("x", Some("old")),
            Some("/a.sock".into()),
            config("Work", "work"),
        )
        .unwrap();

        // Now only in B, with a new comment.
        let f = fetched(vec![
            result(
                sock("A", "/a.sock"),
                SocketKind::Custom,
                FetchOutcome::Offline,
            ),
            result(
                sock("B", "/b.sock"),
                SocketKind::Custom,
                FetchOutcome::Online(vec![key("x", Some("new"))]),
            ),
        ]);
        let changed = update(&mut s, &f);

        assert!(changed);
        assert_eq!(s.keys[0].key.comment.as_deref(), Some("new"));
        assert_eq!(s.keys[0].last_socket.as_deref(), Some(Path::new("/b.sock")));
        assert!(!update(&mut s, &f));
    }
}
