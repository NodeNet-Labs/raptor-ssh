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
- `locations`: `AgentSocket` and the built-in locations per OS
  (`cfg(target_os)` tables).
- `transport`: `fetch_keys(path)`, with one `cfg`'d function per OS family:
  Unix sockets on macOS/Linux, the named pipe on Windows. This is the only
  place that knows how an agent is reached.

`SshKey` and `AgentSocket` are serialized into `settings.json`, so changing
their serde shape changes the settings file format.

### raptor-core
- `settings`: the persistent state in `<config dir>/raptor-ssh/settings.json`
  (`Settings`: `prefs`, sockets, configured keys), the edit rules, loading
  and atomic saving, and `SettingsStore` (the one in-memory copy). Everything
  the app stores permanently lives here.
- `files`: atomic writes, directory creation, Unix permissions (no-op
  elsewhere), `~` expansion, the clock.
- `inventory`: merges the settings with what the agents report right now.
- `output`: renders and writes the generated ssh files; `~/.ssh/config`
  Include detection and insertion.
- `app`: `App`, the state machine behind every command (refresh, edits,
  events), and `AppView`, everything the UI renders.

## Conventions
- The frontend receives one `AppView` after every change (returned by the
  command and emitted as `view-updated`). It holds no state of its own.
- I/O is kept at the edges: `inventory::view`/`update` and `output::render`
  are pure and carry the bulk of the tests.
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
