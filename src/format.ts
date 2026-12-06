import type { Host, Socket, State } from "./api";

/** A key as the UI shows it: saved, or found in an agent and not saved yet. */
export type KeyEntry = {
  fingerprint: string;
  /** The saved name, or the agent's comment for a key that isn't saved. */
  name: string;
  /** The .pub line: "<type> <base64> [comment]". */
  publicKeyLine: string;
  /** Sockets holding it right now; empty means offline. */
  sockets: Socket[];
  /** null while the key isn't saved. */
  hosts: Host[] | null;
};

const ALGORITHMS: Record<string, string> = {
  "ssh-ed25519": "ED25519",
  "ssh-rsa": "RSA",
  "rsa-sha2-256": "RSA",
  "rsa-sha2-512": "RSA",
  "ecdsa-sha2-nistp256": "ECDSA P-256",
  "ecdsa-sha2-nistp384": "ECDSA P-384",
  "ecdsa-sha2-nistp521": "ECDSA P-521",
  "sk-ssh-ed25519@openssh.com": "ED25519-SK",
  "sk-ecdsa-sha2-nistp256@openssh.com": "ECDSA-SK",
};

/** "ssh-ed25519" → "ED25519"; certificates get a " cert" suffix. */
export function algorithmLabel(algorithm: string): string {
  const cert = algorithm.endsWith("-cert-v01@openssh.com");
  const base = cert ? algorithm.replace("-cert-v01@openssh.com", "") : algorithm;
  const label = ALGORITHMS[base] ?? ALGORITHMS[`${base}@openssh.com`] ?? base;
  return cert ? `${label} cert` : label;
}

/** "ssh-ed25519" from a .pub line. */
export function keyType(publicKeyLine: string): string {
  return publicKeyLine.split(" ", 1)[0];
}

/** "SHA256:tZBZOoIMlzFX…z7uXw" — enough to tell keys apart at a glance. */
export function shortFingerprint(fingerprint: string): string {
  const [prefix, hash] = fingerprint.includes(":") ? fingerprint.split(":", 2) : ["", fingerprint];
  const short = hash.length > 16 ? `${hash.slice(0, 10)}…${hash.slice(-5)}` : hash;
  return prefix ? `${prefix}:${short}` : short;
}

/** "git@github.com:2222" */
export function connectionTarget(host: Host): string {
  const user = host.user ? `${host.user}@` : "";
  const port = host.port ? `:${host.port}` : "";
  return `${user}${host.host_name}${port}`;
}

/** Dot class and human label for a scanned socket. */
export function socketStatus(socket: Socket): { dot: string; label: string } {
  if (socket.error) return { dot: "dot--error", label: `Unreachable: ${socket.error}` };
  const count = socket.keys.length;
  return { dot: "dot--online", label: `Online · ${count} ${count === 1 ? "key" : "keys"}` };
}

/** Saved keys by name, then the keys agents hold that aren't saved. */
export function keyEntries({ settings, sockets }: State): KeyEntry[] {
  const saved: KeyEntry[] = settings.keys.map((key) => ({
    fingerprint: key.fingerprint,
    name: key.name,
    publicKeyLine: key.public_key,
    sockets: socketsHolding(sockets, key.fingerprint),
    hosts: settings.hosts.filter((host) => host.key_fingerprint === key.fingerprint),
  }));
  saved.sort((a, b) => a.name.localeCompare(b.name));

  const unsaved = new Map<string, KeyEntry>();
  for (const key of sockets.flatMap((socket) => socket.keys)) {
    if (unsaved.has(key.fingerprint) || saved.some((entry) => entry.fingerprint === key.fingerprint)) continue;
    unsaved.set(key.fingerprint, {
      fingerprint: key.fingerprint,
      name: key.comment,
      publicKeyLine: [key.key_type, key.base64, key.comment].filter(Boolean).join(" "),
      sockets: socketsHolding(sockets, key.fingerprint),
      hosts: null,
    });
  }
  return [...saved, ...unsaved.values()];
}

function socketsHolding(sockets: Socket[], fingerprint: string): Socket[] {
  return sockets.filter((socket) => socket.keys.some((key) => key.fingerprint === fingerprint));
}
