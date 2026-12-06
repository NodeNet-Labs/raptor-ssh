import { useState } from "react";
import type { KeyView, AppView, SocketView } from "./api";
import { KeyCard, KeyCardSkeleton } from "./components/KeyCard";
import { IncludeDialog } from "./components/IncludeDialog";
import { KeyDialog } from "./components/KeyDialog";
import { SettingsDialog } from "./components/SettingsDialog";
import { formatTime, socketStatus } from "./format";
import { useAppView } from "./useAppView";

export default function App() {
  const { appView, apply, refreshing, refresh, warning, dismissWarning, error, dismissError } = useAppView();
  /** The key whose dialog is open, as it was when opened. */
  const [openKey, setOpenKey] = useState<KeyView | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [includeOpen, setIncludeOpen] = useState(false);
  /** The output error the user dismissed; a different one shows again. */
  const [dismissedOutputError, setDismissedOutputError] = useState<string | null>(null);
  const outputError = appView?.output.error ?? null;

  // After saving a key, offer the Include line until it's set up (or hidden).
  const promptForInclude = (saved: AppView) => {
    if (saved.output.included === false && !saved.prefs.hide_include_prompt) setIncludeOpen(true);
  };

  const loaded = appView != null;
  /** False when the launch check is off and nothing has refreshed yet. */
  const checked = appView?.refreshed_at != null;
  const keys = appView?.keys ?? [];
  const configured = keys.filter((k) => k.config);
  const unconfigured = keys.filter((k) => !k.config);
  // A built-in location whose agent didn't answer is usually an app that isn't installed.
  const activeSockets = (appView?.sockets ?? []).filter(
    (s) => s.kind !== "builtin" || s.status.state === "online" || s.status.state === "error",
  );
  const anyOnline = activeSockets.some((s) => s.status.state === "online");
  // Keep the open dialog in sync with refreshes; fall back to the copy taken
  // when it opened if the key has dropped out (agent went offline).
  const liveOpenKey = openKey && keys.find((k) => k.key.fingerprint === openKey.key.fingerprint);

  return (
    <div className="app">
      {/* Doubles as the window title bar: drag anywhere except the buttons. */}
      <header className="topbar" data-tauri-drag-region="deep">
        <h1 className="topbar__title">Raptor SSH</h1>
        {appView?.refreshed_at != null ? (
          <span className="topbar__updated">Updated {formatTime(appView.refreshed_at)}</span>
        ) : (
          loaded && <span className="topbar__updated">Not checked yet</span>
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
          <button
            type="button"
            className="btn btn--icon"
            onClick={() => setSettingsOpen(true)}
            aria-label="Settings"
            title="Settings"
          >
            <GearIcon />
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
          <EmptyState
            checked={checked}
            anyOnline={anyOnline}
            onRefresh={refresh}
            onOpenSettings={() => setSettingsOpen(true)}
          />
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
      {settingsOpen && appView && (
        <SettingsDialog
          appView={appView}
          apply={apply}
          onOpenInclude={() => setIncludeOpen(true)}
          onClose={() => setSettingsOpen(false)}
        />
      )}
      {/* Rendered last so it stacks above Settings when opened from there. */}
      {includeOpen && appView && (
        <IncludeDialog output={appView.output} prefs={appView.prefs} apply={apply} onClose={() => setIncludeOpen(false)} />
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

function EmptyState({
  checked,
  anyOnline,
  onRefresh,
  onOpenSettings,
}: {
  checked: boolean;
  anyOnline: boolean;
  onRefresh: () => void;
  onOpenSettings: () => void;
}) {
  return (
    <div className="empty">
      {!checked ? (
        <>
          <h2>Agents not checked yet</h2>
          <p className="muted">
            Checking on launch is turned off in Settings. Refresh to look for keys in your password managers.
          </p>
          <div>
            <button type="button" className="btn" onClick={onRefresh}>
              Refresh
            </button>
          </div>
        </>
      ) : anyOnline ? (
        <>
          <h2>No keys found</h2>
          <p className="muted">Your password manager agents are running but don't have any SSH keys.</p>
        </>
      ) : (
        <>
          <h2>No password manager agents found</h2>
          <p className="muted">
            Turn on the SSH agent in your password manager, then refresh. Agents in other locations can be
            added in Settings.
          </p>
          <div>
            <button type="button" className="btn" onClick={onOpenSettings}>
              Open Settings
            </button>
          </div>
        </>
      )}
    </div>
  );
}

/** Gear icon (Lucide "settings", ISC license). */
function GearIcon() {
  return (
    <svg
      className="icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.75"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" />
      <circle cx="12" cy="12" r="3" />
    </svg>
  );
}
