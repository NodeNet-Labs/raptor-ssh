//! Combines the saved settings with what the agents report right now.
//!
//! A refresh is three steps:
//! 1. [`current_targets`]: which sockets to check (needs the settings lock).
//! 2. [`fetch_all`]: query them in parallel (no locks held).
//! 3. [`update`]: fold the results into the settings, then [`view`]: what to
//!    show. Neither does I/O, so both are fully unit-tested.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;

use serde::Serialize;

use crate::files::unix_now;
use crate::settings::{KeyConfig, Settings};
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

/// The sockets and keys the UI lists, before the app adds anything about
/// the generated files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Inventory {
    pub sockets: Vec<SocketView>,
    /// Configured keys (by name), then unconfigured live keys (in agent order).
    pub keys: Vec<KeyView>,
    /// Unix seconds of the last socket check; `None` if the agents haven't
    /// been checked yet.
    pub refreshed_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SocketView {
    pub name: String,
    pub path: PathBuf,
    pub kind: SocketKind,
    pub status: SocketStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SocketStatus {
    Online {
        keys: usize,
    },
    Offline,
    Error {
        message: String,
    },
    /// Not checked yet: the launch check is off, or the socket was added
    /// since the last check.
    Unchecked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SocketRef {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyView {
    pub key: SshKey,
    /// `None` for a live key that hasn't been configured.
    pub config: Option<KeyConfig>,
    /// Online sockets currently holding this key; empty means offline.
    pub sockets: Vec<SocketRef>,
    /// For configured keys: the socket it was last seen on.
    pub last_seen: Option<SocketRef>,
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

/// What the agents and the settings say right now: every target with its
/// status (unchecked if `fetched` doesn't cover it), configured keys, and
/// the live keys. With no `fetched`, nothing is live and there is no
/// `refreshed_at`.
pub fn view(settings: &Settings, targets: &[Target], fetched: Option<&Fetched>) -> Inventory {
    let sockets: Vec<SocketView> = targets
        .iter()
        .map(|target| SocketView {
            name: target.socket.name.clone(),
            path: target.socket.path.clone(),
            kind: target.kind,
            status: outcome_for(fetched, &target.socket.path)
                .map_or(SocketStatus::Unchecked, status_of),
        })
        .collect();
    let live = fetched.map(live_keys).unwrap_or_default();
    let live_refs = |fingerprint: &str| {
        live.iter()
            .find(|(key, _)| key.fingerprint == fingerprint)
            .map(|(_, refs)| refs.clone())
            .unwrap_or_default()
    };
    let socket_ref = |path: &Path| SocketRef {
        name: sockets
            .iter()
            .find(|v| v.path == path)
            .map_or_else(|| path.display().to_string(), |v| v.name.clone()),
        path: path.to_path_buf(),
    };

    let mut keys: Vec<KeyView> = settings
        .keys
        .iter()
        .map(|configured| KeyView {
            key: configured.key.clone(),
            config: Some(configured.config.clone()),
            sockets: live_refs(&configured.key.fingerprint),
            last_seen: configured.last_socket.as_deref().map(socket_ref),
        })
        .collect();
    keys.sort_by_cached_key(|k| k.config.as_ref().map(|c| c.name.to_lowercase()));
    keys.extend(
        live.iter()
            .filter(|(key, _)| settings.key(&key.fingerprint).is_none())
            .map(|(key, refs)| KeyView {
                key: key.clone(),
                config: None,
                sockets: refs.clone(),
                last_seen: None,
            }),
    );

    Inventory {
        sockets,
        keys,
        refreshed_at: fetched.map(|f| f.at),
    }
}

/// Live keys, de-duplicated by fingerprint, in target order. Built-in and
/// custom sockets come before `$SSH_AUTH_SOCK`, so a key's first socket is
/// one that can go into the ssh config whenever possible.
fn live_keys(fetched: &Fetched) -> Vec<(SshKey, Vec<SocketRef>)> {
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

fn outcome_for<'a>(fetched: Option<&'a Fetched>, path: &Path) -> Option<&'a FetchOutcome> {
    fetched?
        .results
        .iter()
        .find(|(t, _)| t.socket.path == path)
        .map(|(_, o)| o)
}

fn status_of(outcome: &FetchOutcome) -> SocketStatus {
    match outcome {
        FetchOutcome::Online(keys) => SocketStatus::Online { keys: keys.len() },
        FetchOutcome::Offline => SocketStatus::Offline,
        FetchOutcome::Error(message) => SocketStatus::Error {
            message: message.clone(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::testutil::{config, key};

    fn sock(name: &str, path: &str) -> AgentSocket {
        AgentSocket::new(name, path)
    }

    fn result(
        socket: AgentSocket,
        kind: SocketKind,
        outcome: FetchOutcome,
    ) -> (Target, FetchOutcome) {
        (Target { socket, kind }, outcome)
    }

    fn fetched(results: Vec<(Target, FetchOutcome)>) -> Fetched {
        Fetched {
            results,
            at: 1_700_000_000,
        }
    }

    fn settings_with(sockets: &[AgentSocket]) -> Settings {
        let mut s = Settings::default();
        for socket in sockets {
            s.add_socket(socket.clone()).unwrap();
        }
        s
    }

    fn paths(targets: &[Target]) -> Vec<(&str, SocketKind)> {
        targets
            .iter()
            .map(|t| (t.socket.path.to_str().unwrap(), t.kind))
            .collect()
    }

    /// The view after a check of exactly the sockets in `fetched`.
    fn view_of(settings: &Settings, fetched: &Fetched) -> Inventory {
        let targets: Vec<Target> = fetched.results.iter().map(|(t, _)| t.clone()).collect();
        view(settings, &targets, Some(fetched))
    }

    // ---- targets ----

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

    #[test]
    fn socket_statuses() {
        let f = fetched(vec![
            result(
                sock("Online", "/on.sock"),
                SocketKind::Builtin,
                FetchOutcome::Online(vec![]),
            ),
            result(
                sock("Broken", "/err.sock"),
                SocketKind::Builtin,
                FetchOutcome::Error("x".into()),
            ),
            result(
                sock("SSH_AUTH_SOCK", "/env.sock"),
                SocketKind::Env,
                FetchOutcome::Offline,
            ),
        ]);
        let mut targets: Vec<Target> = f.results.iter().map(|(t, _)| t.clone()).collect();
        // Added since the check.
        targets.push(Target {
            socket: sock("New", "/new.sock"),
            kind: SocketKind::Custom,
        });
        let snap = view(&Settings::default(), &targets, Some(&f));

        let statuses: Vec<_> = snap
            .sockets
            .iter()
            .map(|v| (v.name.as_str(), &v.status))
            .collect();
        assert_eq!(
            statuses,
            vec![
                ("Online", &SocketStatus::Online { keys: 0 }),
                (
                    "Broken",
                    &SocketStatus::Error {
                        message: "x".into()
                    }
                ),
                ("SSH_AUTH_SOCK", &SocketStatus::Offline),
                ("New", &SocketStatus::Unchecked),
            ]
        );
        assert_eq!(snap.refreshed_at, Some(1_700_000_000));
    }

    #[test]
    fn unconfigured_live_keys_are_shown_but_not_saved() {
        let mut s = settings_with(&[sock("A", "/a.sock")]);
        let f = fetched(vec![result(
            sock("A", "/a.sock"),
            SocketKind::Custom,
            FetchOutcome::Online(vec![key("x", Some("laptop"))]),
        )]);
        let changed = update(&mut s, &f);
        let snap = view_of(&s, &f);

        assert!(!changed);
        assert!(s.keys.is_empty());
        assert_eq!(snap.keys.len(), 1);
        let view = &snap.keys[0];
        assert_eq!(view.config, None);
        assert_eq!(
            view.sockets,
            vec![SocketRef {
                name: "A".into(),
                path: "/a.sock".into()
            }]
        );
        assert_eq!(view.last_seen, None);

        // Once the agent goes away the key disappears.
        let offline = fetched(vec![result(
            sock("A", "/a.sock"),
            SocketKind::Custom,
            FetchOutcome::Offline,
        )]);
        update(&mut s, &offline);
        assert!(view_of(&s, &offline).keys.is_empty());
    }

    #[test]
    fn configured_keys_stay_when_offline() {
        let mut s = settings_with(&[sock("A", "/a.sock")]);
        s.configure_key(
            key("x", None),
            Some("/a.sock".into()),
            config("Work", "work"),
        )
        .unwrap();

        let f = fetched(vec![result(
            sock("A", "/a.sock"),
            SocketKind::Custom,
            FetchOutcome::Offline,
        )]);
        let changed = update(&mut s, &f);
        let snap = view_of(&s, &f);

        assert!(!changed);
        let view = &snap.keys[0];
        assert_eq!(view.config.as_ref().unwrap().name, "Work");
        assert!(view.sockets.is_empty());
        assert_eq!(
            view.last_seen,
            Some(SocketRef {
                name: "A".into(),
                path: "/a.sock".into()
            })
        );
    }

    #[test]
    fn last_seen_falls_back_to_path_for_unknown_sockets() {
        let mut s = Settings::default();
        s.configure_key(
            key("x", None),
            Some("/removed.sock".into()),
            config("Work", "work"),
        )
        .unwrap();
        let f = fetched(vec![]);
        update(&mut s, &f);
        let snap = view_of(&s, &f);
        assert_eq!(
            snap.keys[0].last_seen.as_ref().unwrap().name,
            "/removed.sock"
        );
    }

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
        let snap = view_of(&s, &f);

        assert!(changed);
        assert_eq!(s.keys[0].key.comment.as_deref(), Some("new"));
        assert_eq!(s.keys[0].last_socket.as_deref(), Some(Path::new("/b.sock")));
        assert_eq!(snap.keys[0].sockets[0].name, "B");
        assert!(!update(&mut s, &f));
    }

    #[test]
    fn same_key_in_two_agents_is_one_card() {
        let mut s = settings_with(&[sock("A", "/a.sock")]);
        s.configure_key(key("x", None), None, config("Work", "work"))
            .unwrap();
        let f = fetched(vec![
            result(
                sock("A", "/a.sock"),
                SocketKind::Custom,
                FetchOutcome::Online(vec![key("x", None)]),
            ),
            result(
                sock("SSH_AUTH_SOCK", "/env.sock"),
                SocketKind::Env,
                FetchOutcome::Online(vec![key("x", None), key("y", None)]),
            ),
        ]);
        update(&mut s, &f);
        let snap = view_of(&s, &f);

        assert_eq!(snap.keys.len(), 2);
        let names: Vec<_> = snap.keys[0]
            .sockets
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(names, vec!["A", "SSH_AUTH_SOCK"]);
        // The saved socket wins as last_socket over the env one.
        assert_eq!(s.keys[0].last_socket.as_deref(), Some(Path::new("/a.sock")));
        assert_eq!(snap.keys[1].key.fingerprint, "SHA256:y");
    }

    #[test]
    fn key_order_is_configured_by_name_then_live() {
        let mut s = settings_with(&[sock("A", "/a.sock")]);
        s.configure_key(key("1", None), None, config("zeta", "zeta"))
            .unwrap();
        s.configure_key(key("2", None), None, config("Alpha", "alpha"))
            .unwrap();
        let f = fetched(vec![result(
            sock("A", "/a.sock"),
            SocketKind::Custom,
            FetchOutcome::Online(vec![key("u2", None), key("1", None), key("u1", None)]),
        )]);
        update(&mut s, &f);
        let snap = view_of(&s, &f);

        let order: Vec<_> = snap
            .keys
            .iter()
            .map(|k| k.key.fingerprint.as_str())
            .collect();
        assert_eq!(
            order,
            vec!["SHA256:2", "SHA256:1", "SHA256:u2", "SHA256:u1"]
        );
    }

    #[test]
    fn view_serializes_with_tagged_status() {
        let mut s = settings_with(&[sock("A", "/a.sock")]);
        let f = fetched(vec![result(
            sock("A", "/a.sock"),
            SocketKind::Custom,
            FetchOutcome::Online(vec![]),
        )]);
        update(&mut s, &f);
        let json = serde_json::to_value(view_of(&s, &f)).unwrap();
        assert_eq!(
            json["sockets"][0]["status"],
            serde_json::json!({ "state": "online", "keys": 0 })
        );
        assert_eq!(json["sockets"][0]["kind"], "custom");
        assert_eq!(json["refreshed_at"], 1_700_000_000);
    }

    #[test]
    fn unchecked_view_shows_saved_state_only() {
        let mut s = settings_with(&[sock("A", "/a.sock")]);
        s.configure_key(
            key("x", None),
            Some("/a.sock".into()),
            config("Work", "work"),
        )
        .unwrap();
        let targets = [Target {
            socket: sock("A", "/a.sock"),
            kind: SocketKind::Custom,
        }];

        let snap = view(&s, &targets, None);
        assert_eq!(snap.refreshed_at, None);
        assert_eq!(snap.sockets[0].status, SocketStatus::Unchecked);
        assert_eq!(snap.keys.len(), 1);
        assert!(snap.keys[0].sockets.is_empty());
        assert_eq!(
            snap.keys[0].last_seen.as_ref().map(|r| r.name.as_str()),
            Some("A")
        );
    }
}
