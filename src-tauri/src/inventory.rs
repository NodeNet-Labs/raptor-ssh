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

use crate::agent::{self, AgentSocket, SshKey};
use crate::fsutil::unix_now;
use crate::output::OutputStatus;
use crate::settings::{KeyConfig, Settings};

/// Why a socket is being checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// An enabled entry in the settings.
    Settings,
    /// A built-in location not yet in the settings; saved if found online.
    Default,
    /// `$SSH_AUTH_SOCK`; shown but never saved.
    Env,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub socket: AgentSocket,
    pub origin: Origin,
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

/// Everything the UI needs to render.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub sockets: Vec<SocketView>,
    /// Configured keys (by name), then unconfigured live keys (in agent order).
    pub keys: Vec<KeyView>,
    /// Unix seconds of the last socket check; `None` if the agents haven't
    /// been checked yet (see [`unchecked`]).
    pub refreshed_at: Option<u64>,
    /// Current value of the setting; the env socket is absent when false.
    pub include_env_socket: bool,
    /// Current values of the automatic refresh settings.
    pub refresh_on_launch: bool,
    pub refresh_on_focus: bool,
    /// Generated files and `~/.ssh/config` status. Filled in by the app
    /// layer after merging (default here).
    pub output: OutputStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SocketView {
    pub name: String,
    pub path: PathBuf,
    pub enabled: bool,
    /// False for `$SSH_AUTH_SOCK`, which can't be edited or removed.
    pub persisted: bool,
    /// A built-in location: can be disabled but not removed.
    pub builtin: bool,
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
    Disabled,
    /// Added since the last check; the follow-up refresh will fill it in.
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
    /// For configured keys: `~/.ssh/raptor-ssh/keys/<name>.pub`. Filled in
    /// by the app layer after merging.
    pub pub_path: Option<String>,
}

/// Sockets to check: enabled saved sockets, then built-in locations not yet
/// saved, then `$SSH_AUTH_SOCK` if enabled. Each path appears once, and a
/// disabled saved socket is never checked under another origin.
fn targets(
    settings: &Settings,
    defaults: Vec<AgentSocket>,
    env: Option<AgentSocket>,
) -> Vec<Target> {
    let mut out: Vec<Target> = settings
        .sockets
        .iter()
        .filter(|entry| entry.enabled)
        .map(|entry| Target {
            socket: entry.socket.clone(),
            origin: Origin::Settings,
        })
        .collect();

    let known = |path: &Path, out: &[Target]| {
        settings.socket(path).is_some() || out.iter().any(|t| t.socket.path == path)
    };

    for socket in defaults {
        if !known(&socket.path, &out) {
            out.push(Target {
                socket,
                origin: Origin::Default,
            });
        }
    }
    if settings.include_env_socket
        && let Some(socket) = env
        && !known(&socket.path, &out)
    {
        out.push(Target {
            socket,
            origin: Origin::Env,
        });
    }
    out
}

/// [`targets`] with this machine's built-in locations and `$SSH_AUTH_SOCK`.
pub fn current_targets(settings: &Settings) -> Vec<Target> {
    targets(settings, AgentSocket::defaults(), AgentSocket::from_env())
}

fn fetch(socket: &AgentSocket) -> FetchOutcome {
    match agent::fetch_keys(&socket.path) {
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

/// Fold fetch results into `settings`: built-in sockets that responded are
/// saved, and configured keys that are online get their stored key copy and
/// `last_socket` updated. Unconfigured keys are never saved. Returns whether
/// `settings` changed, so callers only write the file when needed.
pub fn update(settings: &mut Settings, fetched: &Fetched) -> bool {
    let mut changed = settings.add_missing_sockets(
        fetched
            .results
            .iter()
            .filter(|(t, o)| t.origin == Origin::Default && *o != FetchOutcome::Offline)
            .map(|(t, _)| t.socket.clone()),
    );

    let sockets = socket_views(settings, Some(fetched));
    let live = live_keys(&sockets, Some(fetched));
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

/// What the agents and the settings say right now. With no `fetched`, the
/// state before any socket check: saved sockets as unchecked (or disabled),
/// configured keys with no live sockets, and no `refreshed_at`.
pub fn view(settings: &Settings, fetched: Option<&Fetched>) -> Inventory {
    let sockets = socket_views(settings, fetched);
    let live = live_keys(&sockets, fetched);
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
            pub_path: None,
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
                pub_path: None,
            }),
    );

    Inventory {
        sockets,
        keys,
        refreshed_at: fetched.map(|f| f.at),
    }
}

/// [`update`], then a [`Snapshot`] of the result.
pub fn merge(settings: &mut Settings, fetched: &Fetched) -> (Snapshot, bool) {
    let changed = update(settings, fetched);
    (snapshot(settings, view(settings, Some(fetched))), changed)
}

/// A [`Snapshot`] of the saved state before any socket check.
pub fn unchecked(settings: &Settings) -> Snapshot {
    snapshot(settings, view(settings, None))
}

fn snapshot(settings: &Settings, inventory: Inventory) -> Snapshot {
    Snapshot {
        sockets: inventory.sockets,
        keys: inventory.keys,
        refreshed_at: inventory.refreshed_at,
        include_env_socket: settings.include_env_socket,
        refresh_on_launch: settings.refresh_on_launch,
        refresh_on_focus: settings.refresh_on_focus,
        output: OutputStatus::default(),
    }
}

/// Saved sockets in their saved order, then the env socket if checked.
fn socket_views(settings: &Settings, fetched: Option<&Fetched>) -> Vec<SocketView> {
    let mut sockets: Vec<SocketView> = settings
        .sockets
        .iter()
        .map(|entry| SocketView {
            name: entry.socket.name.clone(),
            path: entry.socket.path.clone(),
            enabled: entry.enabled,
            persisted: true,
            builtin: AgentSocket::is_builtin(&entry.socket.path),
            status: if !entry.enabled {
                SocketStatus::Disabled
            } else {
                outcome_for(fetched, &entry.socket.path).map_or(SocketStatus::Unchecked, status_of)
            },
        })
        .collect();
    sockets.extend(
        fetched
            .iter()
            .flat_map(|f| &f.results)
            .filter(|(t, _)| t.origin == Origin::Env)
            .map(|(t, o)| SocketView {
                name: t.socket.name.clone(),
                path: t.socket.path.clone(),
                enabled: true,
                persisted: false,
                builtin: false,
                status: status_of(o),
            }),
    );
    sockets
}

/// Live keys, de-duplicated by fingerprint, in socket display order. Saved
/// sockets come first, so a key's first socket is a saved one whenever
/// possible.
fn live_keys(sockets: &[SocketView], fetched: Option<&Fetched>) -> Vec<(SshKey, Vec<SocketRef>)> {
    let mut live: Vec<(SshKey, Vec<SocketRef>)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for view in sockets
        .iter()
        .filter(|v| matches!(v.status, SocketStatus::Online { .. }))
    {
        let Some(FetchOutcome::Online(keys)) = outcome_for(fetched, &view.path) else {
            continue;
        };
        for key in keys {
            let here = SocketRef {
                name: view.name.clone(),
                path: view.path.clone(),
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

    fn sock(name: &str, path: &str) -> AgentSocket {
        AgentSocket::new(name, path)
    }

    fn key(fp: &str, comment: Option<&str>) -> SshKey {
        SshKey {
            algorithm: "ssh-ed25519".into(),
            public_key: format!("AAAA{fp}"),
            fingerprint: format!("SHA256:{fp}"),
            comment: comment.map(Into::into),
        }
    }

    fn config(name: &str) -> KeyConfig {
        KeyConfig {
            name: name.into(),
            host: name.to_lowercase(),
            ..Default::default()
        }
    }

    fn result(
        socket: AgentSocket,
        origin: Origin,
        outcome: FetchOutcome,
    ) -> (Target, FetchOutcome) {
        (Target { socket, origin }, outcome)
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

    fn paths(targets: &[Target]) -> Vec<(&str, Origin)> {
        targets
            .iter()
            .map(|t| (t.socket.path.to_str().unwrap(), t.origin))
            .collect()
    }

    // ---- targets ----

    #[test]
    fn targets_order_and_dedupe() {
        let mut s = settings_with(&[sock("A", "/a.sock"), sock("Off", "/off.sock")]);
        s.set_socket_enabled(Path::new("/off.sock"), false).unwrap();

        let t = targets(
            &s,
            vec![
                sock("A again", "/a.sock"),
                sock("Off again", "/off.sock"),
                sock("D", "/d.sock"),
            ],
            Some(sock("SSH_AUTH_SOCK", "/env.sock")),
        );
        assert_eq!(
            paths(&t),
            vec![
                ("/a.sock", Origin::Settings),
                ("/d.sock", Origin::Default),
                ("/env.sock", Origin::Env)
            ]
        );
    }

    #[test]
    fn env_socket_respects_setting_and_dedupes() {
        let mut s = Settings::default();
        let env = || Some(sock("SSH_AUTH_SOCK", "/d.sock"));

        // Env pointing at a built-in path is checked as the built-in (so it can be saved).
        assert_eq!(
            paths(&targets(&s, vec![sock("D", "/d.sock")], env())),
            vec![("/d.sock", Origin::Default)]
        );

        s.include_env_socket = false;
        assert!(targets(&s, vec![], env()).is_empty());
    }

    // ---- fetch ----

    #[test]
    fn fetch_all_keeps_target_order() {
        let t: Vec<Target> = (0..5)
            .map(|i| Target {
                socket: sock(&format!("S{i}"), &format!("/nonexistent/raptor-{i}.sock")),
                origin: Origin::Settings,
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
    fn seeds_defaults_that_answer_but_not_offline_ones() {
        let mut s = Settings::default();
        let f = fetched(vec![
            result(
                sock("Online", "/on.sock"),
                Origin::Default,
                FetchOutcome::Online(vec![]),
            ),
            result(
                sock("Broken", "/err.sock"),
                Origin::Default,
                FetchOutcome::Error("x".into()),
            ),
            result(
                sock("Gone", "/gone.sock"),
                Origin::Default,
                FetchOutcome::Offline,
            ),
        ]);
        let (snap, changed) = merge(&mut s, &f);

        assert!(changed);
        let saved: Vec<_> = s.sockets.iter().map(|e| e.socket.name.as_str()).collect();
        assert_eq!(saved, vec!["Online", "Broken"]);
        assert_eq!(snap.sockets.len(), 2);
        assert_eq!(snap.sockets[0].status, SocketStatus::Online { keys: 0 });
        assert_eq!(
            snap.sockets[1].status,
            SocketStatus::Error {
                message: "x".into()
            }
        );
        assert_eq!(snap.refreshed_at, Some(1_700_000_000));

        // A second identical merge changes nothing.
        assert!(!merge(&mut s, &f).1);
    }

    #[test]
    fn socket_statuses() {
        let mut s = settings_with(&[sock("Off", "/off.sock"), sock("New", "/new.sock")]);
        s.set_socket_enabled(Path::new("/off.sock"), false).unwrap();
        let f = fetched(vec![result(
            sock("SSH_AUTH_SOCK", "/env.sock"),
            Origin::Env,
            FetchOutcome::Offline,
        )]);
        let (snap, changed) = merge(&mut s, &f);

        assert!(!changed);
        let statuses: Vec<_> = snap
            .sockets
            .iter()
            .map(|v| (v.name.as_str(), v.persisted, &v.status))
            .collect();
        assert_eq!(
            statuses,
            vec![
                ("Off", true, &SocketStatus::Disabled),
                ("New", true, &SocketStatus::Unchecked),
                ("SSH_AUTH_SOCK", false, &SocketStatus::Offline),
            ]
        );
        assert_eq!(s.sockets.len(), 2, "env socket is never saved");
    }

    #[test]
    fn unconfigured_live_keys_are_shown_but_not_saved() {
        let mut s = settings_with(&[sock("A", "/a.sock")]);
        let f = fetched(vec![result(
            sock("A", "/a.sock"),
            Origin::Settings,
            FetchOutcome::Online(vec![key("x", Some("laptop"))]),
        )]);
        let (snap, changed) = merge(&mut s, &f);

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
            Origin::Settings,
            FetchOutcome::Offline,
        )]);
        assert!(merge(&mut s, &offline).0.keys.is_empty());
    }

    #[test]
    fn configured_keys_stay_when_offline() {
        let mut s = settings_with(&[sock("A", "/a.sock")]);
        s.configure_key(key("x", None), Some("/a.sock".into()), config("Work"))
            .unwrap();

        let f = fetched(vec![result(
            sock("A", "/a.sock"),
            Origin::Settings,
            FetchOutcome::Offline,
        )]);
        let (snap, changed) = merge(&mut s, &f);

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
        s.configure_key(key("x", None), Some("/removed.sock".into()), config("Work"))
            .unwrap();
        let (snap, _) = merge(&mut s, &fetched(vec![]));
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
            config("Work"),
        )
        .unwrap();

        // Now only in B, with a new comment.
        let f = fetched(vec![
            result(
                sock("A", "/a.sock"),
                Origin::Settings,
                FetchOutcome::Offline,
            ),
            result(
                sock("B", "/b.sock"),
                Origin::Settings,
                FetchOutcome::Online(vec![key("x", Some("new"))]),
            ),
        ]);
        let (snap, changed) = merge(&mut s, &f);

        assert!(changed);
        assert_eq!(s.keys[0].key.comment.as_deref(), Some("new"));
        assert_eq!(s.keys[0].last_socket.as_deref(), Some(Path::new("/b.sock")));
        assert_eq!(snap.keys[0].sockets[0].name, "B");
        assert!(!merge(&mut s, &f).1);
    }

    #[test]
    fn same_key_in_two_agents_is_one_card() {
        let mut s = settings_with(&[sock("A", "/a.sock")]);
        s.configure_key(key("x", None), None, config("Work"))
            .unwrap();
        let f = fetched(vec![
            result(
                sock("A", "/a.sock"),
                Origin::Settings,
                FetchOutcome::Online(vec![key("x", None)]),
            ),
            result(
                sock("SSH_AUTH_SOCK", "/env.sock"),
                Origin::Env,
                FetchOutcome::Online(vec![key("x", None), key("y", None)]),
            ),
        ]);
        let (snap, _) = merge(&mut s, &f);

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
        s.configure_key(key("1", None), None, config("zeta"))
            .unwrap();
        s.configure_key(key("2", None), None, config("Alpha"))
            .unwrap();
        let f = fetched(vec![result(
            sock("A", "/a.sock"),
            Origin::Settings,
            FetchOutcome::Online(vec![key("u2", None), key("1", None), key("u1", None)]),
        )]);
        let (snap, _) = merge(&mut s, &f);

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
    fn snapshot_serializes_with_tagged_status() {
        let mut s = settings_with(&[sock("A", "/a.sock")]);
        let f = fetched(vec![result(
            sock("A", "/a.sock"),
            Origin::Settings,
            FetchOutcome::Online(vec![]),
        )]);
        let json = serde_json::to_value(merge(&mut s, &f).0).unwrap();
        assert_eq!(
            json["sockets"][0]["status"],
            serde_json::json!({ "state": "online", "keys": 0 })
        );
        assert_eq!(json["sockets"][0]["builtin"], false);
        assert_eq!(json["refreshed_at"], 1_700_000_000);
        assert_eq!(json["include_env_socket"], true);
        assert_eq!(json["refresh_on_launch"], true);
        assert_eq!(json["refresh_on_focus"], false);
    }

    #[test]
    fn unchecked_snapshot_shows_saved_state_only() {
        let mut s = settings_with(&[sock("A", "/a.sock"), sock("B", "/b.sock")]);
        s.set_socket_enabled(Path::new("/b.sock"), false).unwrap();
        s.refresh_on_focus = true;
        s.configure_key(key("x", None), Some("/a.sock".into()), config("Work"))
            .unwrap();
        let before = s.clone();

        let snap = unchecked(&s);
        assert_eq!(s, before);
        assert_eq!(snap.refreshed_at, None);
        assert!(snap.refresh_on_focus);
        assert_eq!(snap.sockets[0].status, SocketStatus::Unchecked);
        assert_eq!(snap.sockets[1].status, SocketStatus::Disabled);
        assert_eq!(snap.keys.len(), 1);
        assert!(snap.keys[0].sockets.is_empty());
        assert_eq!(
            snap.keys[0].last_seen.as_ref().map(|r| r.name.as_str()),
            Some("A")
        );
    }
}
