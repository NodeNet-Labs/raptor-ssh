//! Everything the UI renders, sent to the frontend as JSON. Built from the
//! settings and the last socket check; no I/O except reading
//! `~/.ssh/config` to tell whether it includes the generated config.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;

use crate::output::{self, Layout, OutputStatus};
use crate::settings::{KeyConfig, Prefs, Settings};
use raptor_agents::SshKey;
use raptor_agents::inventory::{FetchOutcome, Fetched, SocketKind, SocketRef, Target, live_keys};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppView {
    pub sockets: Vec<SocketView>,
    /// Configured keys (by name), then unconfigured live keys (in agent order).
    pub keys: Vec<KeyView>,
    /// Unix seconds of the last socket check; `None` if the agents haven't
    /// been checked yet.
    pub refreshed_at: Option<u64>,
    pub prefs: Prefs,
    /// Generated files and `~/.ssh/config` status.
    pub output: OutputStatus,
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
pub struct KeyView {
    pub key: SshKey,
    /// `None` for a live key that hasn't been configured.
    pub config: Option<KeyConfig>,
    /// Online sockets currently holding this key; empty means offline.
    pub sockets: Vec<SocketRef>,
    /// For configured keys: the socket it was last seen on.
    pub last_seen: Option<SocketRef>,
    /// For configured keys: `~/.ssh/raptor-ssh/keys/<name>.pub`.
    pub pub_path: Option<String>,
}

/// Every target with its status (unchecked if `fetched` doesn't cover it),
/// the configured keys and the live ones. With no `fetched`, nothing is
/// live. `layout` is `None` if the home folder is unknown; `error` is the
/// last failure saving the settings or writing the generated files.
pub fn build(
    settings: &Settings,
    targets: &[Target],
    fetched: Option<&Fetched>,
    layout: Option<&Layout>,
    error: Option<String>,
) -> AppView {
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
    let pub_path = |config: &KeyConfig| {
        layout.map(|layout| layout.display(&layout.pub_path(&config.file_stem())))
    };

    let mut keys: Vec<KeyView> = settings
        .keys
        .iter()
        .map(|configured| KeyView {
            key: configured.key.clone(),
            config: Some(configured.config.clone()),
            sockets: live_refs(&configured.key.fingerprint),
            last_seen: configured.last_socket.as_deref().map(socket_ref),
            pub_path: pub_path(&configured.config),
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

    AppView {
        sockets,
        keys,
        refreshed_at: fetched.map(|f| f.at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())),
        prefs: settings.prefs.clone(),
        output: output_status(layout, error),
    }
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

fn output_status(layout: Option<&Layout>, error: Option<String>) -> OutputStatus {
    let Some(layout) = layout else {
        return OutputStatus {
            error: Some("Couldn't find your home folder, so no ssh files can be written.".into()),
            ..Default::default()
        };
    };
    OutputStatus {
        config_path: layout.display(&layout.config_path()),
        include_line: layout.include_line(),
        included: output::include_status(layout),
        error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::testutil::{config, key};
    use crate::settings::testutil::{fetched, result, settings_with, sock};

    /// The view after a check of exactly the sockets in `fetched`.
    fn view_of(settings: &Settings, fetched: &Fetched) -> AppView {
        let targets: Vec<Target> = fetched.results.iter().map(|(t, _)| t.clone()).collect();
        build(settings, &targets, Some(fetched), None, None)
    }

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
        let snap = build(&Settings::default(), &targets, Some(&f), None, None);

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
        let changed = s.update_from(&f);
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
        s.update_from(&offline);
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
        let changed = s.update_from(&f);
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
        s.update_from(&f);
        let snap = view_of(&s, &f);
        assert_eq!(
            snap.keys[0].last_seen.as_ref().unwrap().name,
            "/removed.sock"
        );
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
        s.update_from(&f);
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
        s.update_from(&f);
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
        s.update_from(&f);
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

        let snap = build(&s, &targets, None, None, None);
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
