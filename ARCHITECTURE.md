# SSH Agent Key Manager — Rewrite Architecture

## Summary

This app should be four small modules and a thin shell, about 850 lines without the UI, not 3,200. Apps like this usually grow out of control because the same facts are stored in several places at once. The settings file, the generated config, cached socket lists and UI state each hold their own copy of "which keys and hosts exist". Every feature then needs sync code, and the sync code is where the bugs live.

The rewrite fixes this with one rule and a one-way flow:

- **One source of truth.** The settings JSON is the only state that is saved.
- **Everything else is derived.** The SSH config and `.pub` files are rebuilt from settings every time. Agent sockets are found again on each scan and never saved.
- **Side effects stay at the edges.** Rendering the config is a pure function. Only two small functions write to disk.

## State model

Only the settings file is saved and loaded. Each other piece of data has exactly one owner and is rebuilt from the settings or the system, never edited directly.

| Data | Owner | Saved? | How it is produced |
| --- | --- | --- | --- |
| Saved keys (public key line, name, fingerprint) | settings | Yes | User picks a key from an agent |
| Hosts (alias, hostname, user, port, key fingerprint, socket) | settings | Yes | User edits |
| Output dir, extra socket paths | settings | Yes | User edits; defaults built in |
| Discovered sockets and their keys | discovery | No | Rescanned on demand |
| `~/.ssh/<app>/config` and `keys/*.pub` | config builder | Written, never read back | Rendered from settings on every apply |
| The `Include` line in `~/.ssh/config` | config builder | Written once | Added only if missing |

The app never parses its own generated config to recover state. If the generated files are deleted, one apply rebuilds them exactly.

## Module layout and line budget

There are five files with a strict dependency direction. The four core modules do not import each other. Only `app` imports them. The signatures below are language-neutral, so use the idioms of whatever language the app is in.

| File | Job | Depends on | Budget (lines) |
| --- | --- | --- | --- |
| `settings` | Load and save one JSON file | stdlib only | 60–100 |
| `discovery` | Find candidate agent sockets | stdlib only | 80–130 |
| `agent` | List public keys from one socket | SSH agent library or `ssh-add -L` | 60–90 |
| `sshconfig` | Render config text; write files; add the `Include` line | `settings` data types | 200–260 |
| `app` | Hold state; expose actions; call the others | the four above | 200–290 |
| UI / CLI | Show state; call actions | `app` only | separate budget |

If any file goes past about 1.5× its budget, reviewers should treat that as a design problem, not a sign the feature is complex.

The budgets were raised after the first implementation, counting comments and blank lines. sshconfig carries all validation (including the alias and key checks first planned for app), and app carries the actions the UI needs, a refuse-everything mode for an unusable settings file and a parallel scan.

## Module 1: settings

The settings module has two functions and one plain data type. It knows nothing about SSH.

```
load(path) -> Settings      // missing file -> defaults; bad JSON -> error, never silently reset
save(path, Settings)        // write temp file, fsync, rename over the original

Settings {
  version: 1
  outputDir: "~/.ssh/<app>"
  extraSocketPaths: [string]
  keys:  [ { fingerprint, name, publicKey } ]
  hosts: [ { alias, hostName, user?, port?, keyFingerprint, socketPath?, extra: {string: string} } ]
}
```

Rules:

- Use plain structs and the standard JSON encoder. No getters, setters, observers or change events.
- Keys are identified by their SHA256 fingerprint. Hosts point at a key by fingerprint, not by name or list index.
- `version` is a number. A future migration is one `if version == 1` block in `load`, not a framework.
- The file is written with mode 0600. A failed save must leave the old file intact.
- `extra` holds rare OpenSSH options (`ProxyJump`, `ForwardAgent` and so on) as raw key/value pairs, so the data model does not need a field for every option.

## Module 2: discovery and agent

Discovery is a list of candidate paths plus one loop. Write it as a data table, not as one class per vendor.

```
discover(env, home, extraPaths) -> [Candidate { path, label }]
listKeys(socketPath, timeout) -> [PublicKey { type, base64, comment, fingerprint }] | error
```

`discover` takes the environment and home directory as arguments, so tests can point it at a temp dir. It expands the candidates below, keeps the ones that exist and are sockets, and removes duplicates by real path (`SSH_AUTH_SOCK` is often a symlink to one of the others).

| Label | Path (Linux / macOS) |
| --- | --- |
| Current shell | `$SSH_AUTH_SOCK` |
| 1Password | `~/.1password/agent.sock` / `~/Library/Group Containers/2BUA8C4S2C.com.1password/t/agent.sock` |
| GnuPG | output of `gpgconf --list-dirs agent-ssh-socket` |
| GNOME Keyring / gcr | `$XDG_RUNTIME_DIR/keyring/ssh`, `$XDG_RUNTIME_DIR/gcr/ssh` |
| Bitwarden | `~/.bitwarden-ssh-agent.sock` |
| Secretive (macOS) | `~/Library/Containers/com.maxgoedjen.Secretive.SecretAgent/Data/socket.ssh` |
| OpenSSH ssh-agent | glob `/tmp/ssh-*/agent.*` |
| User-added | `settings.extraSocketPaths` |

These paths are from memory. The implementing agent must check each one against the vendor's current docs before shipping. Adding a vendor later should be one new row, not new code.

`listKeys` sends the agent protocol's request-identities message (type 11) and parses the reply (type 12). Use an existing library where the language has one (for example Go's `x/crypto/ssh/agent`), or run `ssh-add -L` with `SSH_AUTH_SOCK` set to the path. Every call gets a timeout of about 2 seconds, so a dead socket cannot hang the app. A socket that fails is shown as unreachable; it is not an error for the whole scan.

Windows named pipes (`openssh-ssh-agent`) are out of scope unless the app has to run on Windows. If it does, that is one extra candidate row and a pipe dialer in `listKeys`.

## Module 3: sshconfig

The builder is one pure function and two small writers. All of the logic lives in `render`, so all of it is easy to test.

```
render(Settings) -> Output { configText, pubFiles: {filename: contents} }   // pure, no I/O
write(outputDir, Output)                  // atomic writes; prunes stale .pub files in its own keys/ dir
ensureInclude(mainConfigPath, includePath) -> added: bool
```

Output for one host:

```
# Generated by <app>. Do not edit: this file is rebuilt on every apply.

Host github-work
    HostName github.com
    User git
    IdentityFile "~/.ssh/<app>/keys/SHA256_k3Jd...pub"
    IdentitiesOnly yes
    IdentityAgent "~/Library/Group Containers/2BUA8C4S2C.com.1password/t/agent.sock"
```

Why this works: when `IdentityFile` names a public key and the private key is not on disk, OpenSSH asks the agent for the matching key. `IdentitiesOnly yes` stops it from offering every other key in the agent. `IdentityAgent` picks the socket per host.

Rules for `render`:

- Sort hosts by alias so the same settings always give byte-identical output.
- Quote every path. The 1Password macOS path contains a space.
- Reject any value that contains a newline or carriage return. Without this check, a host name could inject a `ProxyCommand` line, which runs arbitrary commands.
- Reject aliases that contain whitespace.
- Build `.pub` filenames from the fingerprint, with `/` and `+` replaced, so names never collide and never need escaping.
- Write the `extra` options after the built-in ones, one per line, under the same newline check.

Rules for `write` and `ensureInclude`:

- Permissions: output dir 0700, config 0600, `.pub` files 0644.
- `write` only deletes files inside its own `keys/` dir. It never touches anything else in `~/.ssh`.
- `ensureInclude` is the only code that touches `~/.ssh/config`. It does nothing if the line is already there. Otherwise it saves a `.bak` copy and puts `Include ~/.ssh/<app>/config` on the first line. The line must go at the top: OpenSSH treats an `Include` that comes after a `Host` line as part of that host block.
- `ensureInclude` runs only when the user asks for it, never on every apply. The user should know that hosts in the included file win over later entries with the same alias, because OpenSSH keeps the first value it sees.

## Module 4: app

The app module is one object that owns the state, a getter that returns a snapshot, and a handful of action functions. The UI reads `state()` and calls actions. It never changes state directly and never touches the other modules.

```
State {
  settings: Settings
  sockets:  [ { path, label, reachable, error?, keys: [PublicKey] } ]   // from the last scan, never saved
  lastError?: string
}

state() -> State                          // a copy; changing it changes nothing
scan()                                    // discover + listKeys on each socket
saveKey(fingerprint, name)                // copies the key line from the scanned sockets into settings
removeKey(fingerprint)                    // refused while any host still uses it
putHost(Host) / removeHost(alias)
installInclude()                          // calls sshconfig.ensureInclude
onChange(callback)                        // optional: one listener so a UI can redraw
```

Every action that changes settings runs the same four steps:

1. Copy the current settings and apply the change to the copy.
2. Validate the copy (unique aliases, known fingerprints, the newline check).
3. `settings.save`, then `sshconfig.render` and `sshconfig.write`.
4. Only if all of that succeeds, swap the copy in as the new state and call the listener.

If any step fails, the old state stays in place and `lastError` is set. Because every change saves and regenerates at once, there is no "dirty" flag and no separate Apply button to keep in sync. Rendering a few dozen hosts takes microseconds, so doing it every time costs nothing.

Run actions one at a time: one mutex, or the UI thread only. That is all the concurrency this app needs.

## Data flow

```
                 +-----------+
                 |  UI / CLI |
                 +-----------+
           actions |     ^ state() snapshot
                   v     |
          +-----------------------+
          |          app          |
          | holds State, one      |
          | action at a time      |
          +-----------------------+
                     | calls
     +---------------+---------------+---------------+
     v               v               v               v
+----------+   +-----------+   +-----------+   +-------------+
| settings |   | discovery |   |   agent   |   |  sshconfig  |
+----------+   +-----------+   +-----------+   +-------------+
     ^ read+write    | finds paths   | reads keys     | writes
     v               v               v                v
+---------------+  +-----------------------------+  +------------------------+
| settings.json |  |       agent sockets         |  | ~/.ssh/<app>/          |
| (only saved   |  | 1Password, GnuPG, ssh-agent |  | config + keys/*.pub    |
|  state)       |  | and others                  |  +------------------------+
+---------------+  +-----------------------------+              ^ Include
                                                    +------------------------+
                                                    | ~/.ssh/config          |
                                                    | one line, on request   |
                                                    +------------------------+
```

Calls only go down. The UI calls actions on `app` and gets snapshots back. `app` is the only caller of the four modules, and `settings.json` is the only file the app ever reads back. A typical session: scan, pick a key, add a host. Each change saves settings and rebuilds `~/.ssh/<app>/` at once. The user installs the `Include` line once.

## Out of scope

Each item below is a common way a small tool turns into 2,000 lines. Reviewers should reject them unless there is a concrete need written down.

- **Parsing the user's `~/.ssh/config`.** The app adds one line to it and nothing else.
- **Reading the generated config back** to recover state. Settings are the only input.
- **Saving discovered sockets or keys** outside of keys the user explicitly picked.
- **An event bus, store library, dependency-injection container or plugin system.** One `onChange` callback is enough.
- **Interfaces with only one implementation**, such as a `SettingsRepository` with a single JSON class behind it.
- **One class per agent vendor.** Vendors are rows in the candidate table.
- **A model for every OpenSSH option.** Common options get fields; everything else goes in `extra`.
- **Watching files or sockets in the background.** The user presses Scan, or the app scans on start.
- **Handling private keys.** The app only ever sees public keys.

## Tests and review checklist

Most tests go on `render`, because that is where the logic lives and it needs no disk or sockets.

| Module | Test |
| --- | --- |
| settings | Round trip: save then load gives equal settings. Missing file gives defaults. Corrupt JSON returns an error and leaves the file untouched. |
| discovery | A fake home dir with a mix of real sockets, regular files and symlinks returns only sockets, with no duplicates. |
| agent | Start a real `ssh-agent` in a temp dir, `ssh-add` a test key, and check that `listKeys` returns its fingerprint. A dead socket path fails within the timeout. |
| sshconfig | Golden-file tests of `render` output. A newline in any field is rejected. Paths with spaces are quoted. `ensureInclude` run twice adds the line only once, at the top. |
| app | A failed save leaves `state()` unchanged. `removeKey` is refused while a host uses that key. |

Reviewer checklist:

- [ ] The core is under about 900 lines, excluding UI and tests.
- [ ] The four core modules do not import each other.
- [ ] `render` does no I/O.
- [ ] Settings is the only file that is ever read back.
- [ ] Every write is atomic, and every file has the permissions listed in Module 3.
- [ ] No input can add a line to the generated config.
- [ ] Nothing in the out-of-scope list was built.
- [ ] Deleting the output dir and changing any setting rebuilds it exactly.

## Implementation order

Deliver in this order, with tests for each before moving on:

1. settings
2. sshconfig
3. discovery + agent
4. app
5. port the existing UI onto app

Constraints for the implementer:

- Stay within each file's line budget. If you think you need more, stop and explain why before writing it.
- Build nothing from the "Out of scope" list.
- Check every socket path in the discovery table against current vendor docs, and note any you changed.
- At the end, report the line count per file and anything you did differently from this doc.