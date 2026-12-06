// Types mirror the Rust structs in src-tauri/crates/raptor (settings, agent,
// app). Field names are snake_case to match the JSON exactly.

import { invoke } from "@tauri-apps/api/core";

/** A key the user saved. */
export type Key = {
  /** "SHA256:…", the key's identity. */
  fingerprint: string;
  name: string;
  /** The .pub line: "<type> <base64> [comment]". */
  public_key: string;
};

export type Host = {
  alias: string;
  host_name: string;
  user: string | null;
  port: number | null;
  key_fingerprint: string;
  /** null: the agent in $SSH_AUTH_SOCK. */
  socket_path: string | null;
  /** Other ssh_config options, name → value. */
  extra: Record<string, string>;
};

export type Settings = {
  version: number;
  output_dir: string;
  extra_socket_paths: string[];
  keys: Key[];
  hosts: Host[];
};

/** A key an agent holds right now. */
export type PublicKey = {
  key_type: string;
  base64: string;
  comment: string;
  fingerprint: string;
};

/** built_in: a known agent location. shell: $SSH_AUTH_SOCK, whose path can
 * change every login. user_added: from Settings. */
export type SocketSource = "built_in" | "shell" | "user_added";

export type Socket = {
  path: string;
  label: string;
  keys: PublicKey[];
  /** Why the agent couldn't be asked; null when it answered. Only sockets
   * the user added are listed when unreachable. */
  error: string | null;
  source: SocketSource;
};

export type State = {
  settings: Settings;
  /** From the last scan. */
  sockets: Socket[];
  /** 'Include "~/.ssh/raptor-ssh/config"' */
  include_line: string;
  include_installed: boolean;
  /** The settings file can't be used; every action is refused. */
  settings_error: string | null;
  /** Why the last action failed. */
  last_error: string | null;
};

// Every command resolves to the new state; a failed action sets last_error.
export const api = {
  scan: () => invoke<State>("scan"),
  saveKey: (fingerprint: string, name: string) => invoke<State>("save_key", { fingerprint, name }),
  removeKey: (fingerprint: string) => invoke<State>("remove_key", { fingerprint }),
  putHost: (replacing: string | null, host: Host) => invoke<State>("put_host", { replacing, host }),
  removeHost: (alias: string) => invoke<State>("remove_host", { alias }),
  setExtraSocketPaths: (paths: string[]) => invoke<State>("set_extra_socket_paths", { paths }),
  installInclude: () => invoke<State>("install_include"),
};

/** Commands only reject if the backend failed unexpectedly. */
export function errorMessage(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return String(error);
}
