# Raptor SSH

A Tauri desktop app that lists the public keys held by password-manager SSH
agents (1Password, Bitwarden, Proton Pass, Secretive, …), lets the user name
them and give them ssh_config settings, and generates
`~/.ssh/raptor-ssh/config` plus one `.pub` file per key, for the user to
`Include` from `~/.ssh/config`. Only public keys are ever read. See README.md
and TECH.md for the product side.

Targets macOS and Linux. Windows code paths exist (agent pipe, built-in
location, file permissions) but have never been compiled or run on Windows.

## Layout

```
src/                     React frontend (Vite, TypeScript)
  api.ts                 Types mirroring the Rust JSON, and every command
src-tauri/               Cargo workspace root and the Tauri app crate
  src/commands.rs        Tauri glue only: commands, refresh triggers, events
  crates/raptor-agents   Talking to SSH agents; no knowledge of settings
  crates/raptor-core     Everything else, independent of Tauri
```

Dependencies point one way: `raptor-agents` ← `raptor-core` ← the Tauri crate.

### raptor-agents
- `key`: `SshKey` (algorithm, base64 blob, SHA256 fingerprint, comment).
- `protocol`: the ssh-agent wire format (request identities, parse answer).
- `locations`: `AgentSocket`, what makes a valid user-added socket, and the
  built-in locations per OS (`cfg(target_os)` tables).
- `transport`: `fetch_keys(path)`, with one `cfg`'d function per OS family:
  Unix sockets on macOS/Linux, the named pipe on Windows. This is the only
  place that knows how an agent is reached.
- `inventory`: the agents' side of a refresh: which sockets to check (the
  built-in locations, never stored; custom sockets; `$SSH_AUTH_SOCK`),
  checking them in parallel, and the live keys they report.

`SshKey` and `AgentSocket` are serialized into `settings.json`, so changing
their serde shape changes the settings file format.

### raptor-core
- `settings`: the persistent state in `<config dir>/raptor-ssh/settings.json`
  (`Settings`: `prefs`, custom sockets, configured keys), the edit rules,
  merging a socket check into the configured keys (`Settings::update_from`),
  loading (`Settings::open`) and saving (`Settings::save`). Everything the app
  stores permanently lives here. `Settings` owns its `SettingsFile`, created
  at startup and never serialized. A file that can't be read or won't parse
  is moved aside and the app starts from defaults; if it can't be moved
  either, or there is no config folder, the app doesn't start.
- `files`: `SettingsFile` (read, atomic save that skips unchanged content,
  backup), atomic writes, directory creation, Unix permissions (no-op
  elsewhere), `~` expansion, the clock.
- `view`: `AppView`, everything the UI renders, built from the settings and
  the last check.
- `output`: renders and writes the generated ssh files; `~/.ssh/config`
  Include detection and insertion.
- `app`: `App`, behind every command: one `Mutex<State>` (settings and last
  check), held for the whole of each command so commands never interleave.

## Conventions
- Every command returns the new `AppView`; the backend never pushes events.
  The frontend decides when to refresh (at launch if enabled, and the Refresh
  button) and holds no state of its own.
- I/O is kept at the edges: `Settings::update_from`, `view::build` (apart from
  reading `~/.ssh/config`) and `output::render` carry the bulk of the tests.
- Error messages shown in the UI are full sentences built in `raptor-core`.
- Platform differences go behind `cfg` inside the module that owns them
  (`transport`, `locations`, `files`), never spread through callers.
- Windows: Bitwarden, 1Password and Proton Pass all serve the single pipe
  `\\.\pipe\openssh-ssh-agent` (the Windows OpenSSH agent service must be
  off), so there is one built-in location there.

## Checks
Run from `src-tauri/`:
```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```
Windows compile check of the library code (needs
`rustup target add x86_64-pc-windows-gnu`; the tests are Unix-only):
```
cargo check -p raptor-core --target x86_64-pc-windows-gnu
```
Frontend, from the repo root: `pnpm build` (runs `tsc`).
