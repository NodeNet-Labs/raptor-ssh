import type { KeyConfig, KeyView, SshKey, SocketStatus } from "./api";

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

/** "SHA256:tZBZOoIMlzFX…z7uXw" — enough to tell keys apart at a glance. */
export function shortFingerprint(fingerprint: string): string {
  const [prefix, hash] = fingerprint.includes(":") ? fingerprint.split(":", 2) : ["", fingerprint];
  const short = hash.length > 16 ? `${hash.slice(0, 10)}…${hash.slice(-5)}` : hash;
  return prefix ? `${prefix}:${short}` : short;
}

export function keyTitle(view: KeyView): string {
  return view.config?.name || view.key.comment || "Unnamed key";
}

/** "git@github.com:22"; null when nothing beyond the Host alias is set. */
export function connectionTarget(config: KeyConfig): string | null {
  if (!config.user && !config.hostname && !config.port) return null;
  const user = config.user ? `${config.user}@` : "";
  const port = config.port ? `:${config.port}` : "";
  return `${user}${config.hostname ?? config.host}${port}`;
}

/** The key as a .pub line: "<algorithm> <base64> [comment]". */
export function publicKeyLine(key: SshKey): string {
  return [key.algorithm, key.public_key, key.comment].filter(Boolean).join(" ");
}

/** Dot class and human label for a socket's status. */
export function socketStatus(status: SocketStatus): { dot: string; label: string } {
  switch (status.state) {
    case "online":
      return { dot: "dot--online", label: `Online · ${status.keys} ${status.keys === 1 ? "key" : "keys"}` };
    case "error":
      return { dot: "dot--error", label: `Error: ${status.message}` };
    case "unchecked":
      return { dot: "dot--offline", label: "Not checked yet" };
    case "disabled":
      return { dot: "dot--offline", label: "Disabled" };
    case "offline":
      return { dot: "dot--offline", label: "Offline" };
  }
}

export function formatTime(unixSeconds: number): string {
  return new Date(unixSeconds * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}
