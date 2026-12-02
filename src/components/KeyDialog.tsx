import { useId, useRef, useState, type ChangeEvent, type FormEvent, type ReactNode } from "react";
import { api, type KeyConfig, type KeyView, type Snapshot } from "../api";
import { algorithmLabel, publicKeyLine } from "../format";
import { technicalInput, useAction } from "../useAction";
import { Dialog } from "./Dialog";
import { OptionsEditor, optionRows, type OptionRow } from "./OptionsEditor";

interface Props {
  /** Latest view of the key (kept up to date while the dialog is open). */
  view: KeyView;
  /** False if the key has vanished from the snapshot (its agent went offline). */
  available: boolean;
  apply: (snapshot: Snapshot) => void;
  onClose: () => void;
}

interface FormState {
  name: string;
  host: string;
  hostname: string;
  port: string;
  user: string;
}

export function KeyDialog({ view, available, apply, onClose }: Props) {
  const { key, config } = view;
  const { busy, error, setError, run } = useAction(apply);

  // The form keeps its own copy: background refreshes update `view` but
  // never overwrite what the user is typing.
  const [form, setForm] = useState<FormState>(() => ({
    name: config?.name ?? key.comment ?? "",
    host: config?.host ?? "",
    hostname: config?.hostname ?? "",
    port: config?.port?.toString() ?? "",
    user: config?.user ?? "",
  }));
  const [options, setOptions] = useState<OptionRow[]>(() => optionRows(config?.options));
  const [confirmingRemove, setConfirmingRemove] = useState(false);

  const field = (name: keyof FormState) => ({
    value: form[name],
    onChange: (e: ChangeEvent<HTMLInputElement>) => setForm((f) => ({ ...f, [name]: e.target.value })),
  });

  const portError = validatePort(form.port);
  const canSave = form.name.trim() !== "" && form.host.trim() !== "" && !portError && !busy;
  const online = view.sockets.length > 0;

  async function save(e: FormEvent) {
    e.preventDefault();
    const built = buildConfig(form, options);
    if (typeof built === "string") return setError(built);
    if (await run(() => api.configureKey(key.fingerprint, built))) onClose();
  }

  async function remove() {
    if (await run(() => api.unconfigureKey(key.fingerprint))) onClose();
  }

  const id = useId();

  return (
    <Dialog title={config ? "Edit key" : "Set up key"} onClose={onClose}>
      <form className="dialog__form" onSubmit={save}>
        <fieldset className="dialog__body plain" disabled={busy}>
          {error && (
            <div className="alert alert--error" role="alert">
              {error}
            </div>
          )}
          {!available && !config && (
            <div className="alert alert--warning" role="status">
              This key's agent went offline. It can be saved once the agent is running again.
            </div>
          )}

          <KeyDetails view={view} />

          <div className="fields">
            <Field id={`${id}-name`} label="Name" hint="Shown on the card and used to name the .pub file.">
              <input id={`${id}-name`} className="input" data-autofocus required {...field("name")} />
            </Field>
            <Field id={`${id}-host`} label="Host" hint={<>The alias you'll type: <code>ssh {form.host.trim() || "host"}</code></>}>
              <input
                id={`${id}-host`}
                className="input input--mono"
                placeholder="github-work"
                required
                {...technicalInput}
                {...field("host")}
              />
            </Field>
            <Field id={`${id}-hostname`} label="HostName" hint="The real address, if it differs from Host.">
              <input
                id={`${id}-hostname`}
                className="input input--mono"
                placeholder="github.com"
                {...technicalInput}
                {...field("hostname")}
              />
            </Field>
            <div className="fields__pair">
              <Field id={`${id}-user`} label="User">
                <input
                  id={`${id}-user`}
                  className="input input--mono"
                  placeholder="git"
                  {...technicalInput}
                  {...field("user")}
                />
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
          </div>

          <OptionsEditor rows={options} onChange={setOptions} />
        </fieldset>

        <footer className="dialog__footer">
          {config &&
            (confirmingRemove ? (
              <div className="confirm">
                <span className="confirm__text">
                  {online ? "It will move back to New keys." : "Its agent is offline, so it will disappear."}
                </span>
                <button type="button" className="btn btn--danger-solid" onClick={remove} disabled={busy}>
                  Remove
                </button>
                <button type="button" className="btn" onClick={() => setConfirmingRemove(false)} disabled={busy}>
                  Keep
                </button>
              </div>
            ) : (
              <button type="button" className="btn btn--danger" onClick={() => setConfirmingRemove(true)} disabled={busy}>
                Remove configuration
              </button>
            ))}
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

function KeyDetails({ view }: { view: KeyView }) {
  const { key, sockets, last_seen } = view;
  const status =
    sockets.length > 0
      ? `Online in ${sockets.map((s) => s.name).join(", ")}`
      : last_seen
        ? `Offline · last seen in ${last_seen.name}`
        : "Offline";

  return (
    <section className="key-details">
      <dl className="info">
        <dt>Type</dt>
        <dd title={key.algorithm}>{algorithmLabel(key.algorithm)}</dd>
        <dt>Fingerprint</dt>
        <dd className="mono">{key.fingerprint}</dd>
        {key.comment && (
          <>
            <dt>Comment</dt>
            <dd>{key.comment}</dd>
          </>
        )}
        <dt>Status</dt>
        <dd>{status}</dd>
      </dl>
      <PublicKey line={publicKeyLine(key)} />
    </section>
  );
}

function PublicKey({ line }: { line: string }) {
  const [state, setState] = useState<"idle" | "copied" | "failed">("idle");
  const textRef = useRef<HTMLElement>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  async function copy() {
    clearTimeout(timer.current);
    try {
      await navigator.clipboard.writeText(line);
      setState("copied");
    } catch {
      // Fall back to selecting it so ⌘C works.
      const el = textRef.current;
      if (el) window.getSelection()?.selectAllChildren(el);
      setState("failed");
    }
    timer.current = setTimeout(() => setState("idle"), 2000);
  }

  return (
    <div className="pubkey">
      <div className="pubkey__head">
        <span className="field__label">Public key</span>
        <button type="button" className="btn btn--small" onClick={copy}>
          {state === "copied" ? "Copied" : state === "failed" ? "Press ⌘C" : "Copy"}
        </button>
      </div>
      <code ref={textRef} className="pubkey__text">
        {line}
      </code>
    </div>
  );
}

function Field({
  id,
  label,
  hint,
  error,
  children,
}: {
  id: string;
  label: string;
  hint?: ReactNode;
  error?: string | null;
  children: ReactNode;
}) {
  return (
    <div className="field">
      <label className="field__label" htmlFor={id}>
        {label}
      </label>
      {children}
      {error ? <span className="field__error">{error}</span> : hint && <span className="field__hint">{hint}</span>}
    </div>
  );
}

function validatePort(port: string): string | null {
  const value = port.trim();
  if (value === "") return null;
  const n = Number(value);
  return /^\d+$/.test(value) && n >= 1 && n <= 65535 ? null : "Use a number from 1 to 65535.";
}

/** Turn the form into a KeyConfig, or return an error message. Blank
 * optional fields are omitted; the backend does the full validation. */
function buildConfig(form: FormState, rows: OptionRow[]): KeyConfig | string {
  const options: Record<string, string> = {};
  const seen = new Set<string>();
  for (const row of rows) {
    const key = row.key.trim();
    const value = row.value.trim();
    if (!key && !value) continue;
    if (!key) return `The option with value "${value}" needs a name.`;
    if (!value) return `${key} needs a value.`;
    if (seen.has(key.toLowerCase())) return `${key} is listed more than once.`;
    seen.add(key.toLowerCase());
    options[key] = value;
  }

  const config: KeyConfig = { name: form.name.trim(), host: form.host.trim() };
  if (form.hostname.trim()) config.hostname = form.hostname.trim();
  if (form.user.trim()) config.user = form.user.trim();
  if (form.port.trim()) config.port = Number(form.port.trim());
  if (Object.keys(options).length > 0) config.options = options;
  return config;
}
