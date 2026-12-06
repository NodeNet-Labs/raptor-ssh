import { useId, useState, type ChangeEvent, type FormEvent } from "react";
import { api, type Host, type State } from "../api";
import type { KeyEntry } from "../format";
import { technicalInput, useAction } from "../useAction";
import { Dialog } from "./Dialog";
import { Field } from "./Field";
import { OptionsEditor, optionRows, type OptionRow } from "./OptionsEditor";

interface Props {
  /** The key the host uses. */
  entry: KeyEntry;
  /** null for a new host. */
  host: Host | null;
  apply: (state: State) => void;
  /** Called with the new state after the host was saved. */
  onSaved: (state: State) => void;
  onClose: () => void;
}

interface FormState {
  alias: string;
  hostName: string;
  user: string;
  port: string;
  /** "" for the agent in $SSH_AUTH_SOCK. */
  socketPath: string;
}

export function HostDialog({ entry, host, apply, onSaved, onClose }: Props) {
  const { busy, error, setError, run } = useAction(apply);
  const socketChoices = agentChoices(entry, host);
  const [form, setForm] = useState<FormState>(() => ({
    alias: host?.alias ?? "",
    hostName: host?.host_name ?? "",
    user: host?.user ?? "",
    port: host?.port?.toString() ?? "",
    socketPath: host ? (host.socket_path ?? "") : (socketChoices[0]?.path ?? ""),
  }));
  const [options, setOptions] = useState<OptionRow[]>(() => optionRows(host?.extra));
  // The alias saved last. Settings can be saved even when the action fails
  // afterwards (writing the ssh files), and a retry must replace that host.
  const [savedAlias, setSavedAlias] = useState(host?.alias ?? null);
  const id = useId();

  const field = (name: keyof FormState) => ({
    value: form[name],
    onChange: (e: ChangeEvent<HTMLInputElement | HTMLSelectElement>) =>
      setForm((f) => ({ ...f, [name]: e.target.value })),
  });

  const portError = validatePort(form.port);
  const canSave = form.alias.trim() !== "" && form.hostName.trim() !== "" && !portError && !busy;

  async function save(e: FormEvent) {
    e.preventDefault();
    const built = buildHost(form, options, entry.fingerprint);
    if (typeof built === "string") return setError(built);
    const saved = await run(async () => {
      const next = await api.putHost(savedAlias, built);
      if (next.settings.hosts.some((h) => h.alias === built.alias)) setSavedAlias(built.alias);
      return next;
    });
    if (saved) onSaved(saved);
  }

  async function remove() {
    if (savedAlias && (await run(() => api.removeHost(savedAlias)))) onClose();
  }

  return (
    <Dialog title={host ? `Host ${host.alias}` : `New host for ${entry.name}`} onClose={onClose}>
      <form className="dialog__form" onSubmit={save}>
        <fieldset className="dialog__body plain" disabled={busy}>
          {error && (
            <div className="alert alert--error" role="alert">
              {error}
            </div>
          )}

          <div className="fields">
            <Field id={`${id}-alias`} label="Host" hint={<>The alias you'll type: <code>ssh {form.alias.trim() || "host"}</code></>}>
              <input
                id={`${id}-alias`}
                className="input input--mono"
                placeholder="github-work"
                data-autofocus
                required
                {...technicalInput}
                {...field("alias")}
              />
            </Field>
            <Field id={`${id}-hostname`} label="HostName" hint="The real address.">
              <input
                id={`${id}-hostname`}
                className="input input--mono"
                placeholder="github.com"
                required
                {...technicalInput}
                {...field("hostName")}
              />
            </Field>
            <div className="fields__pair">
              <Field id={`${id}-user`} label="User">
                <input id={`${id}-user`} className="input input--mono" placeholder="git" {...technicalInput} {...field("user")} />
              </Field>
              <Field id={`${id}-port`} label="Port" error={portError}>
                <input
                  id={`${id}-port`}
                  className="input input--mono"
                  inputMode="numeric"
                  placeholder="22"
                  aria-invalid={portError ? true : undefined}
                  {...technicalInput}
                  {...field("port")}
                />
              </Field>
            </div>
            <Field id={`${id}-agent`} label="Agent" hint="Where ssh asks for this key (IdentityAgent).">
              <select id={`${id}-agent`} className="input" {...field("socketPath")}>
                {socketChoices.map((choice) => (
                  <option key={choice.path} value={choice.path}>
                    {choice.label}
                  </option>
                ))}
                <option value="">Default agent ($SSH_AUTH_SOCK)</option>
              </select>
            </Field>
          </div>

          <OptionsEditor rows={options} onChange={setOptions} />
        </fieldset>

        <footer className="dialog__footer">
          {savedAlias && (
            <button type="button" className="btn btn--danger" onClick={remove} disabled={busy}>
              Remove host
            </button>
          )}
          <span className="spacer" />
          <button type="button" className="btn" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn--primary" disabled={!canSave}>
            Save
          </button>
        </footer>
      </form>
    </Dialog>
  );
}

/** The agents holding the key, plus the host's current one if the last
 * scan didn't find the key there. $SSH_AUTH_SOCK isn't offered by path: it can change every login,
 * so it's the "Default agent" choice instead. */
function agentChoices(entry: KeyEntry, host: Host | null): { path: string; label: string }[] {
  const choices = entry.sockets
    .filter((socket) => socket.source !== "shell")
    .map((socket) => ({ path: socket.path, label: `${socket.label} — ${socket.path}` }));
  const current = host?.socket_path;
  if (current && !choices.some((choice) => choice.path === current)) {
    choices.push({ path: current, label: `${current} (key not found there in the last scan)` });
  }
  return choices;
}

function validatePort(port: string): string | null {
  const value = port.trim();
  if (value === "") return null;
  const n = Number(value);
  return /^\d+$/.test(value) && n >= 1 && n <= 65535 ? null : "Use a number from 1 to 65535.";
}

/** Turn the form into a Host, or return an error message. The backend
 * checks everything that could break the config. */
function buildHost(form: FormState, rows: OptionRow[], fingerprint: string): Host | string {
  const extra: Record<string, string> = {};
  const seen = new Set<string>();
  for (const row of rows) {
    const name = row.key.trim();
    const value = row.value.trim();
    if (!name && !value) continue;
    if (!name) return `The option with value "${value}" needs a name.`;
    if (!value) return `${name} needs a value.`;
    if (seen.has(name.toLowerCase())) return `${name} is listed more than once.`;
    seen.add(name.toLowerCase());
    extra[name] = value;
  }

  return {
    alias: form.alias.trim(),
    host_name: form.hostName.trim(),
    user: form.user.trim() || null,
    port: form.port.trim() ? Number(form.port.trim()) : null,
    key_fingerprint: fingerprint,
    socket_path: form.socketPath || null,
    extra,
  };
}
