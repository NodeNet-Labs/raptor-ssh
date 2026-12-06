import { useState, type FormEvent } from "react";
import { api, type Socket, type State } from "../api";
import { socketStatus } from "../format";
import { technicalInput, useAction } from "../useAction";
import { Dialog } from "./Dialog";

interface Props {
  state: State;
  apply: (state: State) => void;
  onOpenInclude: () => void;
  onClose: () => void;
}

/** The agents found, sockets the user added, and the generated ssh config. */
export function SettingsDialog({ state, apply, onOpenInclude, onClose }: Props) {
  const { settings } = state;
  const { busy, error, run } = useAction(apply);
  const [newPath, setNewPath] = useState("");

  async function setPaths(paths: string[]) {
    if (!(await run(() => api.setExtraSocketPaths(paths)))) return false;
    return (await run(api.scan)) !== null;
  }

  async function add(e: FormEvent) {
    e.preventDefault();
    const path = newPath.trim();
    if (settings.extra_socket_paths.includes(path) || (await setPaths([...settings.extra_socket_paths, path]))) {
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
          <span className="field__label">Agents found</span>
          <p className="field__hint">The known places of common password managers and ssh-agent are always checked.</p>
        </div>
        <ul className="socket-list">
          {state.sockets.map((socket) => (
            <SocketRow key={socket.path} socket={socket} />
          ))}
        </ul>

        <form className="add-socket" onSubmit={add}>
          <span className="field__label">Your agent sockets</span>
          {settings.extra_socket_paths.length > 0 && (
            <ul className="socket-list">
              {settings.extra_socket_paths.map((path) => (
                <li key={path} className="socket-row">
                  <div className="socket-row__main socket-row__path mono">{path}</div>
                  <button
                    type="button"
                    className="btn btn--small btn--danger"
                    disabled={busy}
                    onClick={() => setPaths(settings.extra_socket_paths.filter((p) => p !== path))}
                  >
                    Remove
                  </button>
                </li>
              ))}
            </ul>
          )}
          <div className="input-row">
            <input
              {...technicalInput}
              className="input input--mono"
              placeholder="~/path/to/agent.sock"
              aria-label="Socket path"
              value={newPath}
              disabled={busy}
              onChange={(e) => setNewPath(e.target.value)}
            />
            <button type="submit" className="btn btn--primary" disabled={busy || !newPath.trim()}>
              Add
            </button>
          </div>
        </form>

        <section className="ssh-config">
          <span className="field__label">SSH config</span>
          <div className="ssh-config__row">
            <span className={`dot ${state.include_installed ? "dot--online" : "dot--offline"}`} aria-hidden="true" />
            <div className="ssh-config__main">
              <code className="ssh-config__path">{settings.output_dir}/config</code>
              <span className="muted">
                {state.include_installed ? "Included in ~/.ssh/config" : "Not included in ~/.ssh/config yet"}
              </span>
            </div>
            <button type="button" className="btn btn--small" onClick={onOpenInclude}>
              {state.include_installed ? "Details" : "Set up Include…"}
            </button>
          </div>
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

function SocketRow({ socket }: { socket: Socket }) {
  const { dot, label } = socketStatus(socket);

  return (
    <li className="socket-row">
      <span className={`dot ${dot}`} aria-hidden="true" />
      <div className="socket-row__main">
        <div className="socket-row__name">{socket.label}</div>
        <div className="socket-row__path mono" title={socket.path}>
          {socket.path}
        </div>
        <div className={`socket-row__status${socket.error ? " text-error" : ""}`}>{label}</div>
      </div>
    </li>
  );
}
