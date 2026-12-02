import { useState } from "react";
import type { KeyView, Snapshot, SocketView } from "./api";
import { KeyCard, KeyCardSkeleton } from "./components/KeyCard";
import { IncludeDialog } from "./components/IncludeDialog";
import { KeyDialog } from "./components/KeyDialog";
import { SocketsDialog } from "./components/SocketsDialog";
import { formatTime, socketStatus } from "./format";
import { useSnapshot } from "./useSnapshot";

export default function App() {
  const { snapshot, apply, refreshing, refresh, warning, dismissWarning, error, dismissError } = useSnapshot();
  /** The key whose dialog is open, as it was when opened. */
  const [openKey, setOpenKey] = useState<KeyView | null>(null);
  const [agentsOpen, setAgentsOpen] = useState(false);
  const [includeOpen, setIncludeOpen] = useState(false);
  /** The output error the user dismissed; a different one shows again. */
  const [dismissedOutputError, setDismissedOutputError] = useState<string | null>(null);
  const outputError = snapshot?.output.error ?? null;

  // After saving a key, offer the Include line until it's set up (or hidden).
  const promptForInclude = (saved: Snapshot) => {
    if (saved.output.included === false && !saved.output.hide_include_prompt) setIncludeOpen(true);
  };

  const loaded = snapshot?.refreshed_at != null;
  const keys = snapshot?.keys ?? [];
  const configured = keys.filter((k) => k.config);
  const unconfigured = keys.filter((k) => !k.config);
  const activeSockets = (snapshot?.sockets ?? []).filter((s) => s.status.state !== "disabled");
  const anyOnline = activeSockets.some((s) => s.status.state === "online");
  // Keep the open dialog in sync with refreshes; fall back to the copy taken
  // when it opened if the key has dropped out (agent went offline).
  const liveOpenKey = openKey && keys.find((k) => k.key.fingerprint === openKey.key.fingerprint);

  return (
    <div className="app">
      {/* Doubles as the window title bar: drag anywhere except the buttons. */}
      <header className="topbar" data-tauri-drag-region="deep">
        <h1 className="topbar__title">Raptor SSH</h1>
        {snapshot?.refreshed_at != null && (
          <span className="topbar__updated">Updated {formatTime(snapshot.refreshed_at)}</span>
        )}
        <ul className="agents" aria-label="Agents">
          {activeSockets.map((s) => (
            <AgentChip key={s.path} socket={s} />
          ))}
        </ul>
        <div className="topbar__actions">
          <button
            type="button"
            className={`btn btn--refresh${refreshing ? " is-refreshing" : ""}`}
            onClick={refresh}
            aria-busy={refreshing}
          >
            Refresh
          </button>
          <button type="button" className="btn" onClick={() => setAgentsOpen(true)}>
            Agents
          </button>
        </div>
      </header>

      {warning && <Banner kind="warning" message={warning} onDismiss={dismissWarning} />}
      {error && <Banner kind="error" message={error} onDismiss={dismissError} />}
      {outputError && outputError !== dismissedOutputError && (
        <Banner kind="error" message={outputError} onDismiss={() => setDismissedOutputError(outputError)} />
      )}

      <main className="content">
        {!loaded ? (
          <section className="section">
            <h2 className="section__title">Keys</h2>
            <div className="grid">
              <KeyCardSkeleton />
              <KeyCardSkeleton />
              <KeyCardSkeleton />
            </div>
          </section>
        ) : keys.length === 0 ? (
          <EmptyState anyOnline={anyOnline} onOpenAgents={() => setAgentsOpen(true)} />
        ) : (
          <>
            <section className="section">
              <h2 className="section__title">
                Configured <span className="count">{configured.length}</span>
              </h2>
              {configured.length > 0 ? (
                <div className="grid">
                  {configured.map((k) => (
                    <KeyCard key={k.key.fingerprint} view={k} onOpen={() => setOpenKey(k)} />
                  ))}
                </div>
              ) : (
                <p className="muted">No keys configured yet. Pick one from the new keys below to set it up.</p>
              )}
            </section>

            {unconfigured.length > 0 && (
              <section className="section">
                <h2 className="section__title">
                  New keys <span className="count">{unconfigured.length}</span>
                </h2>
                <p className="section__hint muted">
                  Found in your password managers but not configured. They only show while their agent is
                  running.
                </p>
                <div className="grid">
                  {unconfigured.map((k) => (
                    <KeyCard key={k.key.fingerprint} view={k} onOpen={() => setOpenKey(k)} />
                  ))}
                </div>
              </section>
            )}
          </>
        )}
      </main>

      {openKey && (
        <KeyDialog
          key={openKey.key.fingerprint}
          view={liveOpenKey ?? openKey}
          available={liveOpenKey != null}
          apply={apply}
          onSaved={promptForInclude}
          onClose={() => setOpenKey(null)}
        />
      )}
      {agentsOpen && snapshot && (
        <SocketsDialog
          snapshot={snapshot}
          apply={apply}
          onOpenInclude={() => setIncludeOpen(true)}
          onClose={() => setAgentsOpen(false)}
        />
      )}
      {/* Rendered last so it stacks above the Agents dialog when opened from there. */}
      {includeOpen && snapshot && (
        <IncludeDialog output={snapshot.output} apply={apply} onClose={() => setIncludeOpen(false)} />
      )}
    </div>
  );
}

function AgentChip({ socket }: { socket: SocketView }) {
  const { dot, label } = socketStatus(socket.status);

  return (
    <li className="chip" title={`${label}\n${socket.path}`}>
      <span className={`dot ${dot}`} aria-hidden="true" />
      {socket.name}
    </li>
  );
}

function Banner({
  kind,
  message,
  onDismiss,
}: {
  kind: "warning" | "error";
  message: string;
  onDismiss: () => void;
}) {
  return (
    <div className={`banner banner--${kind}`} role={kind === "error" ? "alert" : "status"}>
      <span>{message}</span>
      <button type="button" className="banner__close" onClick={onDismiss} aria-label="Dismiss">
        ×
      </button>
    </div>
  );
}

function EmptyState({ anyOnline, onOpenAgents }: { anyOnline: boolean; onOpenAgents: () => void }) {
  return (
    <div className="empty">
      {anyOnline ? (
        <>
          <h2>No keys found</h2>
          <p className="muted">Your password manager agents are running but don't have any SSH keys.</p>
        </>
      ) : (
        <>
          <h2>No password manager agents found</h2>
          <p className="muted">
            Turn on the SSH agent in your password manager, then refresh. Agents in other locations can be
            added under Agents.
          </p>
          <div>
            <button type="button" className="btn" onClick={onOpenAgents}>
              Open Agents
            </button>
          </div>
        </>
      )}
    </div>
  );
}
