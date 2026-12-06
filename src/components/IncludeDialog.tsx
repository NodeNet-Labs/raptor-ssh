import { useState } from "react";
import { api, type State } from "../api";
import { useAction } from "../useAction";
import { Snippet } from "./Copy";
import { Dialog } from "./Dialog";

interface Props {
  includeLine: string;
  installed: boolean;
  apply: (state: State) => void;
  onClose: () => void;
}

/** Explains the Include line and offers to add it to ~/.ssh/config. */
export function IncludeDialog({ includeLine, installed, apply, onClose }: Props) {
  const { busy, error, run } = useAction(apply);
  const [added, setAdded] = useState(false);
  const finished = installed || added;

  async function add() {
    if (await run(api.installInclude)) setAdded(true);
  }

  return (
    <Dialog title="Use your Raptor SSH hosts" onClose={onClose}>
      <div className="dialog__body">
        {error && (
          <div className="alert alert--error" role="alert">
            {error}
          </div>
        )}

        {added ? (
          <div className="alert alert--success" role="status">
            Added the Include line to the top of <code>~/.ssh/config</code>. The file as it was before, if there
            was one, is in <code>~/.ssh/config.bak</code>.
          </div>
        ) : installed ? (
          <div className="alert alert--success" role="status">
            <code>~/.ssh/config</code> already includes the generated config. Your hosts are ready to use.
          </div>
        ) : (
          <>
            <p>
              ssh won't see these hosts until <code>~/.ssh/config</code> includes the generated config. Add this line
              at the very top of the file, before any <code>Host</code> or <code>Match</code> lines:
            </p>
            <Snippet text={includeLine} />
            <p>Or let Raptor SSH add it for you. Your current config is copied to ~/.ssh/config.bak first.</p>
          </>
        )}
        <p className="muted">
          ssh uses the first value it finds for each setting, so a host here wins over a later host with the same
          name in <code>~/.ssh/config</code>.
        </p>
      </div>

      <footer className="dialog__footer">
        <span className="spacer" />
        {finished ? (
          <button type="button" className="btn btn--primary" onClick={onClose}>
            Done
          </button>
        ) : (
          <>
            <button type="button" className="btn" onClick={onClose}>
              Close
            </button>
            <button type="button" className="btn btn--primary" onClick={add} disabled={busy}>
              Add it for me
            </button>
          </>
        )}
      </footer>
    </Dialog>
  );
}
