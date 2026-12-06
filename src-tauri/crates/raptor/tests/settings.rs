use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;

use raptor::settings::{self, Host, Key, LoadError, Settings};

#[test]
fn saved_settings_load_back_equal_and_private() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("raptor-ssh").join("settings.json");
    let settings = Settings {
        extra_socket_paths: vec!["/run/agent.sock".to_string()],
        keys: vec![Key {
            fingerprint: "SHA256:abc".to_string(),
            name: "Work".to_string(),
            public_key: "ssh-ed25519 AAAA work".to_string(),
        }],
        hosts: vec![Host {
            alias: "github-work".to_string(),
            host_name: "github.com".to_string(),
            user: Some("git".to_string()),
            port: Some(2222),
            key_fingerprint: "SHA256:abc".to_string(),
            socket_path: None,
            extra: BTreeMap::from([("ForwardAgent".to_string(), "no".to_string())]),
        }],
        ..Settings::default()
    };

    settings::save(&path, &settings).unwrap();

    assert_eq!(settings::load(&path).unwrap(), settings);
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn missing_file_gives_defaults() {
    let dir = tempfile::tempdir().unwrap();

    let settings = settings::load(&dir.path().join("settings.json")).unwrap();

    assert_eq!(settings, Settings::default());
}

#[test]
fn failed_save_keeps_the_old_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    settings::save(&path, &Settings::default()).unwrap();
    let old_content = fs::read_to_string(&path).unwrap();
    // The file itself stays writable; only creating the temp file fails.
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
    let changed = Settings {
        output_dir: "~/elsewhere".to_string(),
        ..Settings::default()
    };

    let result = settings::save(&path, &changed);

    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    assert!(result.is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), old_content);
}

#[test]
fn unusable_file_is_an_error_and_left_untouched() {
    let cases = [
        ("not JSON", "{ not json"),
        (
            "from before the rewrite",
            r#"{"sockets": [], "keys": [], "refresh_on_launch": true}"#,
        ),
        (
            "a newer version",
            r#"{"version": 2, "output_dir": "~/.ssh/raptor-ssh",
                "extra_socket_paths": [], "keys": [], "hosts": []}"#,
        ),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");

    for (case, content) in cases {
        fs::write(&path, content).unwrap();

        let result = settings::load(&path);

        assert!(
            matches!(
                result,
                Err(LoadError::Parse(_) | LoadError::UnsupportedVersion(_))
            ),
            "{case}: {result:?}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), content, "{case}");
    }
}
