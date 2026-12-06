import { useId, useRef, useState, type FormEvent } from "react";
import { api, type State } from "../api";
import { algorithmLabel, connectionTarget, keyType, type KeyEntry } from "../format";
import { useAction } from "../useAction";
import { CopyButton } from "./Copy";
import { Dialog } from "./Dialog";
import { Field } from "./Field";

interface Props {
  entry: KeyEntry;
  apply: (state: State) => void;
  /** Opens the host dialog: an existing host's alias, or null for a new one. */
  onEditHost: (alias: string | null) => void;
  onClose: () => void;
}

/** Names a key and lists the hosts that use it. Saving a new key goes
 * straight on to adding its first host. */
export function KeyDialog({ entry, apply, onEditHost, onClose }: Props) {
  const { hosts } = entry;
  const { busy, error, run } = useAction(apply);
  const [name, setName] = useState(entry.name);
  const [confirmingRemove, setConfirmingRemove] = useState(false);
  const id = useId();

  async function save(e: FormEvent) {
    e.preventDefault();
    if (!(await run(() => api.saveKey(entry.fingerprint, name)))) return;
    if (hosts === null) onEditHost(null);
  }

  async function remove() {
    if (await run(() => api.removeKey(entry.fingerprint))) onClose();
  }

  return (
    <Dialog title={hosts ? "Key" : "Save key"} onClose={onClose}>
      <form className="dialog__form" onSubmit={save}>
        <fieldset className="dialog__body plain" disabled={busy}>
          {error && (
            <div className="alert alert--error" role="alert">
              {error}
            </div>
          )}

          <KeyDetails entry={entry} />

          <Field id={`${id}-name`} label="Name" hint="Shown on the card. Only Raptor SSH uses it.">
            <div className="input-row">
              <input
                id={`${id}-name`}
                className="input"
                data-autofocus
                required
                value={name}
                onChange={(e) => setName(e.target.value)}
              />
              <button type="submit" className="btn btn--primary" disabled={!name.trim() || busy}>
                {hosts ? "Rename" : "Save key"}
              </button>
            </div>
          </Field>

          {hosts && (
            <div>
              <span className="field__label">Hosts</span>
              {hosts.length > 0 && (
                <ul className="socket-list">
                  {hosts.map((host) => (
                    <li key={host.alias} className="socket-row">
                      <div className="socket-row__main">
                        <div className="socket-row__name mono">ssh {host.alias}</div>
                        <div className="socket-row__path mono">{connectionTarget(host)}</div>
                      </div>
                      <button type="button" className="btn btn--small" onClick={() => onEditHost(host.alias)}>
                        Edit
                      </button>
                    </li>
                  ))}
                </ul>
              )}
              <button type="button" className="btn btn--small" onClick={() => onEditHost(null)}>
                + Add host
              </button>
            </div>
          )}
        </fieldset>

        <footer className="dialog__footer">
          {hosts &&
            (confirmingRemove ? (
              <div className="confirm">
                <span className="confirm__text">It goes back to the keys found in your agents.</span>
                <button type="button" className="btn btn--danger-solid" onClick={remove} disabled={busy}>
                  Remove
                </button>
                <button type="button" className="btn" onClick={() => setConfirmingRemove(false)} disabled={busy}>
                  Keep
                </button>
              </div>
            ) : (
              <button
                type="button"
                className="btn btn--danger"
                onClick={() => setConfirmingRemove(true)}
                disabled={busy || hosts.length > 0}
                title={hosts.length > 0 ? "Remove its hosts first." : undefined}
              >
                Remove key
              </button>
            ))}
          <span className="spacer" />
          <button type="button" className="btn" onClick={onClose}>
            Close
          </button>
        </footer>
      </form>
    </Dialog>
  );
}

function KeyDetails({ entry }: { entry: KeyEntry }) {
  const textRef = useRef<HTMLElement>(null);
  const type = keyType(entry.publicKeyLine);
  const status =
    entry.sockets.length > 0 ? `Online in ${entry.sockets.map((socket) => socket.label).join(", ")}` : "Offline";

  return (
    <section className="key-details">
      <dl className="info">
        <dt>Type</dt>
        <dd title={type}>{algorithmLabel(type)}</dd>
        <dt>Fingerprint</dt>
        <dd className="mono">{entry.fingerprint}</dd>
        <dt>Status</dt>
        <dd>{status}</dd>
      </dl>
      <div className="pubkey">
        <div className="pubkey__head">
          <span className="field__label">Public key</span>
          <CopyButton text={entry.publicKeyLine} selectRef={textRef} />
        </div>
        <code ref={textRef} className="pubkey__text">
          {entry.publicKeyLine}
        </code>
      </div>
    </section>
  );
}
