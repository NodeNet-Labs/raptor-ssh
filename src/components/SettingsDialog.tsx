import { useState, type FormEvent } from "react";
import { api, type AppView, type SocketView } from "../api";
import { socketStatus } from "../format";
import { technicalInput, useAction } from "../useAction";
import { Dialog } from "./Dialog";

interface Props {
  appView: AppView;
  apply: (appView: AppView) => void;
  onOpenInclude: () => void;
  onClose: () => void;
}

/** Agents (sockets), automatic refresh, and the generated ssh config. */
export function SettingsDialog({ appView, apply, onOpenInclude, onClose }: Props) {
  const { output, prefs } = appView;
  const { busy, error, run } = useAction(apply);
  const [newName, setNewName] = useState("");
  const [newPath, setNewPath] = useState("");

  async function add(e: FormEvent) {
    e.preventDefault();
    if (await run(() => api.addSocket(newName, newPath))) {
      setNewName("");
      setNewPath("");
    }
  }

  return (
    <Dialog title="Settings" onClose={onClose} closeOnBackdrop className="dialog--wide">
      <div className="dialog__body">
        {error && (
          <div className="alert alert--error" role="alert">
            {error}
          </div>
        )}

        <div>
          <span className="field__label">Agents</span>
          <p className="field__hint">
            Agent sockets checked for SSH keys. The built-in locations of common password managers are always
            checked.
          </p>
        </div>

        <ul className="socket-list">
          {appView.sockets.map((socket) => (
            <SocketRow
              key={socket.path}
              socket={socket}
              busy={busy}
              onRemove={() => run(() => api.removeSocket(socket.path))}
            />
          ))}
        </ul>

        <label className="check">
          <input
            type="checkbox"
            role="switch"
            className="switch"
            checked={prefs.include_env_socket}
            disabled={busy}
            onChange={(e) => run(() => api.setPrefs({ ...prefs, include_env_socket: e.target.checked }))}
          />
          <span>
            Also check <code>$SSH_AUTH_SOCK</code>
            <span className="field__hint">The system agent for this login session. It changes every login, so it's never saved.</span>
          </span>
        </label>

        <form className="add-socket" onSubmit={add}>
          <span className="field__label">Add an agent</span>
          <div className="add-socket__row">
            <input
              className="input"
              placeholder="Name"
              aria-label="Agent name"
              value={newName}
              disabled={busy}
              onChange={(e) => setNewName(e.target.value)}
            />
            <input
              {...technicalInput}
              className="input input--mono"
              placeholder="~/path/to/agent.sock"
              aria-label="Socket path"
              value={newPath}
              disabled={busy}
              onChange={(e) => setNewPath(e.target.value)}
            />
            <button type="submit" className="btn btn--primary" disabled={busy || !newName.trim() || !newPath.trim()}>
              Add
            </button>
          </div>
        </form>

        <section className="auto-refresh">
          <span className="field__label">Automatic refresh</span>
          <p className="field__hint">
            Checking an agent can make a locked password manager ask you to unlock it. The Refresh button always
            works.
          </p>
          <label className="check">
            <input
              type="checkbox"
              role="switch"
              className="switch"
              checked={prefs.refresh_on_launch}
              disabled={busy}
              onChange={(e) => run(() => api.setPrefs({ ...prefs, refresh_on_launch: e.target.checked }))}
            />
            <span>
              Check agents when the app opens
              <span className="field__hint">When off, saved keys are shown until you refresh.</span>
            </span>
          </label>
          <label className="check">
            <input
              type="checkbox"
              role="switch"
              className="switch"
              checked={prefs.refresh_on_focus}
              disabled={busy}
              onChange={(e) => run(() => api.setPrefs({ ...prefs, refresh_on_focus: e.target.checked }))}
            />
            <span>
              Check agents when the window is focused
              <span className="field__hint">At most once every 2 seconds.</span>
            </span>
          </label>
        </section>

        <section className="ssh-config">
          <span className="field__label">SSH config</span>
          <div className="ssh-config__row">
            <span
              className={`dot ${output.included ? "dot--online" : "dot--offline"}`}
              aria-hidden="true"
            />
            <div className="ssh-config__main">
              <code className="ssh-config__path">{output.config_path}</code>
              <span className="muted">
                {output.included === true
                  ? "Included in ~/.ssh/config"
                  : output.included === false
                    ? "Not included in ~/.ssh/config yet"
                    : "Couldn't read ~/.ssh/config"}
              </span>
            </div>
            <button type="button" className="btn btn--small" onClick={onOpenInclude}>
              {output.included ? "Details" : "Set up Include…"}
            </button>
          </div>
          <label className="check">
            <input
              type="checkbox"
              role="switch"
              className="switch"
              checked={!prefs.hide_include_prompt}
              disabled={busy}
              onChange={(e) => run(() => api.setPrefs({ ...prefs, hide_include_prompt: !e.target.checked }))}
            />
            <span>
              Offer to set up the Include after saving a key
              <span className="field__hint">Only shown while ~/.ssh/config doesn't include the generated config.</span>
            </span>
          </label>
        </section>
      </div>

      <footer className="dialog__footer">
        <span className="spacer" />
        <button type="button" className="btn" onClick={onClose}>
          Done
        </button>
      </footer>
    </Dialog>
  );
}

function SocketRow({ socket, busy, onRemove }: { socket: SocketView; busy: boolean; onRemove: () => void }) {
  const { dot, label } = socketStatus(socket.status);

  return (
    <li className="socket-row">
      <span className={`dot ${dot}`} aria-hidden="true" />
      <div className="socket-row__main">
        <div className="socket-row__name">
          {socket.name}
          {socket.kind === "builtin" && <span className="badge">Built-in</span>}
          {socket.kind === "env" && <span className="badge">Environment</span>}
        </div>
        <div className="socket-row__path mono" title={socket.path}>
          {socket.path}
        </div>
        <div className={`socket-row__status${socket.status.state === "error" ? " text-error" : ""}`}>{label}</div>
      </div>
      {socket.kind === "custom" && (
        <div className="socket-row__actions">
          <button type="button" className="btn btn--small btn--danger" onClick={onRemove} disabled={busy}>
            Remove
          </button>
        </div>
      )}
    </li>
  );
}
