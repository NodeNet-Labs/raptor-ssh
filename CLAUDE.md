# Raptor SSH

A Tauri desktop app that lists the public keys held by SSH agents
(1Password, Bitwarden, Proton Pass, Secretive, GnuPG, ssh-agent, …), lets the
user save keys and give them hosts, and generates `~/.ssh/raptor-ssh/config`
plus one `.pub` file per saved key, for the user to `Include` from
`~/.ssh/config`. Only public keys are ever read. See README.md and TECH.md for
the product side, and ARCHITECTURE.md for the design this code follows.

Targets macOS and Linux only; the core uses Unix APIs and doesn't build on
Windows.

## Layout

```
src/                     React frontend (Vite, TypeScript)
  api.ts                 Types mirroring the Rust JSON, and every command
  format.ts              KeyEntry (saved and found keys) and display helpers
src-tauri/               The one Rust crate (lib name `raptor`)
  src/lib.rs             `run`: builds the Tauri app around `App`
  src/commands.rs        Tauri glue only: one command per app action
  src/*.rs               The core modules below
```

### The core
Four modules that don't import each other, and `app` on top of them. The one
exception: `sshconfig` reads the data types from `settings`. None of the five
may import `tauri`: the compiler no longer enforces it, so reviewers do.

- `settings`: `Settings` (keys, hosts, output dir, extra socket paths) in
  `<config dir>/raptor-ssh/settings.json`, `load` and atomic `save`. The only
  state that is saved, and the only file the app reads back.
- `sshconfig`: `render` (pure: settings → config text and `.pub` files, and
  every check that keeps a value from breaking the config), `write`,
  `is_included` / `ensure_include` for the one line in `~/.ssh/config`.
- `discovery`: the table of known agent socket paths, plus ssh-agent's own
  folders, `$SSH_AUTH_SOCK` and user-added paths; keeps the ones that are
  sockets, each real socket once. Adding an agent is one table row.
- `agent`: `list_keys(path, timeout)`, the ssh-agent protocol by hand.
- `app`: `App`, behind every command: one `Mutex<State>` held for the whole
  of each action. Every change copies the settings, edits the copy, renders it
  (validation), saves it, then swaps it in and writes the generated files.

## Conventions
- Every command returns the new `State`; a failed action sets `last_error`
  instead of rejecting. The frontend holds no state of its own beyond open
  dialogs and form fields; it scans at launch and on the Scan button.
- If the settings file can't be loaded, `settings_error` is set and every
  action is refused, so the user's file is never overwritten.
- The old settings format is not migrated: the app is early alpha.
- Error messages shown in the UI are full sentences built in the core.
- Tests live in `src-tauri/tests/`, one file per core module, through the
  public API. The agent and discovery tests bind Unix sockets.
- Line budgets per module are in ARCHITECTURE.md; going well past one is a
  design question to raise, not something to just do.

## Checks
Run from `src-tauri/`:
```
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
```
Frontend, from the repo root: `pnpm build` (runs `tsc`).
