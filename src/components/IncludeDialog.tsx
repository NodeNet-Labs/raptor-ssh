import { useState } from "react";
import { api, type IncludeOutcome, type OutputStatus, type AppView, type Prefs } from "../api";
import { useAction } from "../useAction";
import { Snippet } from "./Copy";
import { Dialog } from "./Dialog";

interface Props {
  output: OutputStatus;
  prefs: Prefs;
  apply: (appView: AppView) => void;
  onClose: () => void;
}

/** Explains the Include line and offers to add it to ~/.ssh/config. */
export function IncludeDialog({ output, prefs, apply, onClose }: Props) {
  const { busy, error, run } = useAction(apply);
  const [outcome, setOutcome] = useState<IncludeOutcome | null>(null);
  const alreadyIncluded = output.included === true && outcome === null;
  const finished = outcome !== null || alreadyIncluded;

  async function add() {
    await run(async () => {
      const response = await api.addInclude();
      setOutcome(response.outcome);
      return response.view;
    });
  }

  return (
    <Dialog title="Use your Raptor SSH hosts" onClose={onClose}>
      <div className="dialog__body">
        {error && (
          <div className="alert alert--error" role="alert">
            {error}
          </div>
        )}

        {outcome ? (
          <Outcome outcome={outcome} />
        ) : alreadyIncluded ? (
          <div className="alert alert--success" role="status">
            <code>~/.ssh/config</code> already includes <code>{output.config_path}</code>. Your hosts are ready to
            use.
          </div>
        ) : (
          <>
            <p>
              ssh won't see these hosts until <code>~/.ssh/config</code> includes the generated config. Add this line
              at the very top of the file, before any <code>Host</code> or <code>Match</code> lines:
            </p>
            {output.included === null && (
              <div className="alert alert--warning" role="status">
                Couldn't read <code>~/.ssh/config</code> to check whether it's already there.
              </div>
            )}
            <Snippet text={output.include_line} />
            <p>Or let Raptor SSH add it for you. Your current config is backed up first, to:</p>
            <code className="path-box">~/.ssh/config.raptor-ssh-backup-&lt;date&gt;-&lt;time&gt;-utc</code>
          </>
        )}
      </div>

      <footer className="dialog__footer">
        <label className="check check--inline">
          <input
            type="checkbox"
            checked={prefs.hide_include_prompt}
            disabled={busy}
            onChange={(e) => run(() => api.setPrefs({ ...prefs, hide_include_prompt: e.target.checked }))}
          />
          Don't show this again
        </label>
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

function Outcome({ outcome }: { outcome: IncludeOutcome }) {
  if (outcome.result === "already_included") {
    return (
      <div className="alert alert--success" role="status">
        <code>~/.ssh/config</code> already includes it, so nothing was changed.
      </div>
    );
  }
  if (outcome.backup === null) {
    return (
      <div className="alert alert--success" role="status">
        Created <code>~/.ssh/config</code> with the Include line. There was no config before, so nothing was backed up.
      </div>
    );
  }
  return (
    <>
      <div className="alert alert--success" role="status">
        Added the Include line to the top of <code>~/.ssh/config</code>.
      </div>
      <p>Your previous config was backed up to:</p>
      <Snippet text={outcome.backup} />
    </>
  );
}
