// Types mirror the Rust structs in src-tauri/src/{agent/key,settings,inventory}.rs.
// Field names are snake_case to match the JSON exactly.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export interface SshKey {
  algorithm: string;
  /** Base64 key blob, as in a .pub file. */
  public_key: string;
  /** "SHA256:…" — the key's identity. */
  fingerprint: string;
  comment: string | null;
}

/** Optional fields are omitted (not null) when unset. */
export interface KeyConfig {
  name: string;
  host: string;
  hostname?: string;
  port?: number;
  user?: string;
  options?: Record<string, string>;
}

export interface SocketRef {
  name: string;
  path: string;
}

export interface KeyView {
  key: SshKey;
  /** null for a live key that hasn't been configured. */
  config: KeyConfig | null;
  /** Online sockets holding the key; empty means offline. */
  sockets: SocketRef[];
  last_seen: SocketRef | null;
  /** For configured keys: "~/.ssh/raptor-ssh/keys/<name>.pub". */
  pub_path: string | null;
}

export type SocketStatus =
  | { state: "online"; keys: number }
  | { state: "offline" }
  | { state: "error"; message: string }
  | { state: "disabled" }
  | { state: "unchecked" };

export interface SocketView {
  name: string;
  path: string;
  enabled: boolean;
  /** false for $SSH_AUTH_SOCK. */
  persisted: boolean;
  /** Built-in location: can be disabled, not removed. */
  builtin: boolean;
  status: SocketStatus;
}

/** The generated files and whether ~/.ssh/config uses them. */
export interface OutputStatus {
  /** "~/.ssh/raptor-ssh/config" */
  config_path: string;
  /** "Include ~/.ssh/raptor-ssh/config" */
  include_line: string;
  /** null if ~/.ssh/config couldn't be read. */
  included: boolean | null;
  /** Last failure writing the generated files. */
  error: string | null;
  hide_include_prompt: boolean;
}

export type IncludeOutcome =
  | { result: "already_included" }
  /** backup is null when there was no ~/.ssh/config before. */
  | { result: "added"; backup: string | null };

export interface AddIncludeResponse {
  outcome: IncludeOutcome;
  snapshot: Snapshot;
}

export interface Snapshot {
  sockets: SocketView[];
  /** Configured keys (by name), then unconfigured live keys. */
  keys: KeyView[];
  /** Unix seconds; null if the agents haven't been checked yet. */
  refreshed_at: number | null;
  include_env_socket: boolean;
  refresh_on_launch: boolean;
  refresh_on_focus: boolean;
  output: OutputStatus;
}

export const SNAPSHOT_EVENT = "snapshot-updated";
/** A socket check began (any trigger); the next SNAPSHOT_EVENT ends it. */
export const REFRESH_STARTED_EVENT = "refresh-started";

export const api = {
  /** null while the launch refresh is still running. */
  getSnapshot: () => invoke<Snapshot | null>("get_snapshot"),
  getSettingsWarning: () => invoke<string | null>("get_settings_warning"),
  refresh: () => invoke<Snapshot>("refresh"),

  addSocket: (name: string, path: string) => invoke<Snapshot>("add_socket", { name, path }),
  updateSocket: (path: string, name: string, newPath: string) =>
    invoke<Snapshot>("update_socket", { path, name, new_path: newPath }),
  setSocketEnabled: (path: string, enabled: boolean) =>
    invoke<Snapshot>("set_socket_enabled", { path, enabled }),
  removeSocket: (path: string) => invoke<Snapshot>("remove_socket", { path }),
  setIncludeEnvSocket: (include: boolean) => invoke<Snapshot>("set_include_env_socket", { include }),

  configureKey: (fingerprint: string, config: KeyConfig) =>
    invoke<Snapshot>("configure_key", { fingerprint, config }),
  unconfigureKey: (fingerprint: string) => invoke<Snapshot>("unconfigure_key", { fingerprint }),

  setHideIncludePrompt: (hide: boolean) => invoke<Snapshot>("set_hide_include_prompt", { hide }),
  setRefreshOnLaunch: (enabled: boolean) => invoke<Snapshot>("set_refresh_on_launch", { enabled }),
  setRefreshOnFocus: (enabled: boolean) => invoke<Snapshot>("set_refresh_on_focus", { enabled }),
  addInclude: () => invoke<AddIncludeResponse>("add_include"),
};

export function onSnapshot(callback: (snapshot: Snapshot) => void): Promise<UnlistenFn> {
  return listen<Snapshot>(SNAPSHOT_EVENT, (event) => callback(event.payload));
}

export function onRefreshStarted(callback: () => void): Promise<UnlistenFn> {
  return listen(REFRESH_STARTED_EVENT, () => callback());
}

/** Commands reject with a plain string; anything else is unexpected. */
export function errorMessage(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return String(error);
}
