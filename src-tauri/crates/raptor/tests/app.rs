use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::thread;

use raptor::app::App;
use raptor::settings::{self, Host, Key, Settings};

const FINGERPRINT: &str = "SHA256:abc";

fn host(alias: &str) -> Host {
    Host {
        alias: alias.to_string(),
        host_name: "github.com".to_string(),
        user: None,
        port: None,
        key_fingerprint: FINGERPRINT.to_string(),
        socket_path: None,
        extra: BTreeMap::new(),
    }
}

/// An app in `home`, its settings file already holding `hosts` and one key.
fn open_app(home: &Path, hosts: Vec<Host>) -> (App, PathBuf) {
    let settings_path = home.join("config/settings.json");
    let settings = Settings {
        keys: vec![Key {
            fingerprint: FINGERPRINT.to_string(),
            name: "Work".to_string(),
            public_key: "ssh-ed25519 AAAA work".to_string(),
        }],
        hosts,
        ..Settings::default()
    };
    settings::save(&settings_path, &settings).unwrap();
    let app = App::open(settings_path.clone(), home.to_path_buf(), HashMap::new());
    (app, settings_path)
}

#[test]
fn a_change_rebuilds_the_generated_files_under_home() {
    let home = tempfile::tempdir().unwrap();
    let (app, _) = open_app(home.path(), vec![]);

    let state = app.put_host(None, host("github-work"));

    assert_eq!(state.last_error, None);
    let config = fs::read_to_string(home.path().join(".ssh/raptor-ssh/config")).unwrap();
    assert!(config.contains("Host github-work"), "{config}");
    assert!(
        home.path()
            .join(".ssh/raptor-ssh/keys/SHA256_abc.pub")
            .exists()
    );
}

#[test]
fn failed_save_leaves_the_state_unchanged() {
    let home = tempfile::tempdir().unwrap();
    let (app, settings_path) = open_app(home.path(), vec![]);
    let before = settings::load(&settings_path).unwrap();
    let settings_dir = settings_path.parent().unwrap();
    fs::set_permissions(settings_dir, fs::Permissions::from_mode(0o500)).unwrap();

    let state = app.put_host(None, host("github-work"));

    fs::set_permissions(settings_dir, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(state.last_error.is_some());
    assert_eq!(state.settings, before);
}

#[test]
fn put_host_renames_the_host_it_replaces() {
    let home = tempfile::tempdir().unwrap();
    let (app, _) = open_app(home.path(), vec![host("old")]);

    let state = app.put_host(Some("old"), host("new"));

    let aliases: Vec<&str> = state
        .settings
        .hosts
        .iter()
        .map(|host| host.alias.as_str())
        .collect();
    assert_eq!(aliases, ["new"]);
}

#[test]
fn a_key_in_use_cannot_be_removed() {
    let home = tempfile::tempdir().unwrap();
    let (app, _) = open_app(home.path(), vec![host("github-work")]);

    let state = app.remove_key(FINGERPRINT);

    assert!(state.last_error.is_some());
    assert_eq!(state.settings.keys.len(), 1);
}

#[test]
fn unusable_settings_refuse_every_change_and_stay_untouched() {
    let home = tempfile::tempdir().unwrap();
    let settings_path = home.path().join("settings.json");
    fs::write(&settings_path, "{ not json").unwrap();
    let app = App::open(
        settings_path.clone(),
        home.path().to_path_buf(),
        HashMap::new(),
    );

    let state = app.put_host(None, host("github-work"));

    assert!(state.settings_error.is_some());
    assert!(state.settings.hosts.is_empty());
    assert_eq!(fs::read_to_string(&settings_path).unwrap(), "{ not json");
}

#[test]
fn scan_hides_unreachable_built_in_agents_but_not_added_ones() {
    let home = tempfile::tempdir().unwrap();
    let (app, _) = open_app(home.path(), vec![]);
    let running = home.path().join(".1password/agent.sock");
    let quit = home.path().join(".bitwarden-ssh-agent.sock");
    let added = home.path().join("mine.sock");
    serve_empty_agent(&running);
    leave_stale_socket(&quit);
    leave_stale_socket(&added);
    app.set_extra_socket_paths(vec![added.display().to_string()]);

    let state = app.scan();

    let found = |path: &Path| state.sockets.iter().find(|socket| socket.path == path);
    assert!(found(&running).is_some_and(|socket| socket.error.is_none()));
    assert!(found(&quit).is_none());
    assert!(found(&added).is_some_and(|socket| socket.error.is_some()));
}

/// An agent at `path` that answers every request with no keys.
fn serve_empty_agent(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let listener = UnixListener::bind(path).unwrap();
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0; 5];
            if stream.read_exact(&mut request).is_ok() {
                // Length 5: IDENTITIES_ANSWER (12), then a key count of 0.
                let _ = stream.write_all(&[0, 0, 0, 5, 12, 0, 0, 0, 0]);
            }
        }
    });
}

/// A socket file with nothing listening, as an agent that quit leaves it.
fn leave_stale_socket(path: &Path) {
    drop(UnixListener::bind(path).unwrap());
}
