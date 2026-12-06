import { useState } from "react";
import type { Socket, State } from "./api";
import { HostDialog } from "./components/HostDialog";
import { IncludeDialog } from "./components/IncludeDialog";
import { KeyCard, KeyCardSkeleton } from "./components/KeyCard";
import { KeyDialog } from "./components/KeyDialog";
import { SettingsDialog } from "./components/SettingsDialog";
import { keyEntries, socketStatus } from "./format";
import { useAppState } from "./useAppState";

/** At most one dialog is open. Keys are found by fingerprint in the latest
 * state, so a dialog follows scans and saves while it's open. */
type OpenDialog =
  | { kind: "key"; fingerprint: string }
  | { kind: "host"; fingerprint: string; alias: string | null }
  | { kind: "settings" }
  | { kind: "include" }
  | null;

export default function App() {
  const { state, apply, scanning, scan, error, dismissError } = useAppState();
  const [open, setOpen] = useState<OpenDialog>(null);

  if (state?.settings_error) {
    return (
      <div className="app">
        <header className="topbar" data-tauri-drag-region="deep">
          <h1 className="topbar__title">Raptor SSH</h1>
        </header>
        <main className="content">
          <div className="empty">
            <h2>Your settings can't be read</h2>
            <p className="muted">{state.settings_error}</p>
          </div>
        </main>
      </div>
    );
  }

  const entries = state ? keyEntries(state) : [];
  const saved = entries.filter((entry) => entry.hosts !== null);
  const unsaved = entries.filter((entry) => entry.hosts === null);
  const openEntry = open && "fingerprint" in open ? entries.find((e) => e.fingerprint === open.fingerprint) : undefined;

  // After a host is saved, offer the Include line until it's set up.
  const hostSaved = (next: State, fingerprint: string) =>
    setOpen(next.include_installed ? { kind: "key", fingerprint } : { kind: "include" });

  return (
    <div className="app">
      {/* Doubles as the window title bar: drag anywhere except the buttons. */}
      <header className="topbar" data-tauri-drag-region="deep">
        <h1 className="topbar__title">Raptor SSH</h1>
        <ul className="agents" aria-label="Agents">
          {state?.sockets.map((socket) => <AgentChip key={socket.path} socket={socket} />)}
        </ul>
        <div className="topbar__actions">
          <button
            type="button"
            className={`btn btn--refresh${scanning ? " is-refreshing" : ""}`}
            onClick={scan}
            aria-busy={scanning}
          >
            Scan
          </button>
          <button
            type="button"
            className="btn btn--icon"
            onClick={() => setOpen({ kind: "settings" })}
            aria-label="Settings"
            title="Settings"
          >
            <GearIcon />
          </button>
        </div>
      </header>

      {error && (
        <div className="banner banner--error" role="alert">
          <span>{error}</span>
          <button type="button" className="banner__close" onClick={dismissError} aria-label="Dismiss">
            ×
          </button>
        </div>
      )}

      <main className="content">
        {!state ? (
          <section className="section">
            <h2 className="section__title">Keys</h2>
            <div className="grid">
              <KeyCardSkeleton />
              <KeyCardSkeleton />
              <KeyCardSkeleton />
            </div>
          </section>
        ) : entries.length === 0 ? (
          <EmptyState anyAgent={state.sockets.length > 0} onOpenSettings={() => setOpen({ kind: "settings" })} />
        ) : (
          <>
            <section className="section">
              <h2 className="section__title">
                Saved <span className="count">{saved.length}</span>
              </h2>
              {saved.length > 0 ? (
                <div className="grid">
                  {saved.map((entry) => (
                    <KeyCard
                      key={entry.fingerprint}
                      entry={entry}
                      onOpen={() => setOpen({ kind: "key", fingerprint: entry.fingerprint })}
                    />
                  ))}
                </div>
              ) : (
                <p className="muted">No keys saved yet. Pick one from the keys found below.</p>
              )}
            </section>

            {unsaved.length > 0 && (
              <section className="section">
                <h2 className="section__title">
                  Found in your agents <span className="count">{unsaved.length}</span>
                </h2>
                <p className="section__hint muted">These only show while their agent is running.</p>
                <div className="grid">
                  {unsaved.map((entry) => (
                    <KeyCard
                      key={entry.fingerprint}
                      entry={entry}
                      onOpen={() => setOpen({ kind: "key", fingerprint: entry.fingerprint })}
                    />
                  ))}
                </div>
              </section>
            )}
          </>
        )}
      </main>

      {open?.kind === "key" && openEntry && (
        <KeyDialog
          key={openEntry.fingerprint}
          entry={openEntry}
          apply={apply}
          onEditHost={(alias) => setOpen({ kind: "host", fingerprint: openEntry.fingerprint, alias })}
          onClose={() => setOpen(null)}
        />
      )}
      {open?.kind === "host" && openEntry && (
        <HostDialog
          entry={openEntry}
          host={openEntry.hosts?.find((host) => host.alias === open.alias) ?? null}
          apply={apply}
          onSaved={(next) => hostSaved(next, openEntry.fingerprint)}
          onClose={() => setOpen({ kind: "key", fingerprint: openEntry.fingerprint })}
        />
      )}
      {open?.kind === "settings" && state && (
        <SettingsDialog
          state={state}
          apply={apply}
          onOpenInclude={() => setOpen({ kind: "include" })}
          onClose={() => setOpen(null)}
        />
      )}
      {open?.kind === "include" && state && (
        <IncludeDialog
          includeLine={state.include_line}
          installed={state.include_installed}
          apply={apply}
          onClose={() => setOpen(null)}
        />
      )}
    </div>
  );
}

function AgentChip({ socket }: { socket: Socket }) {
  const { dot, label } = socketStatus(socket);

  return (
    <li className="chip" title={`${label}\n${socket.path}`}>
      <span className={`dot ${dot}`} aria-hidden="true" />
      {socket.label}
    </li>
  );
}

function EmptyState({ anyAgent, onOpenSettings }: { anyAgent: boolean; onOpenSettings: () => void }) {
  return (
    <div className="empty">
      {anyAgent ? (
        <>
          <h2>No keys found</h2>
          <p className="muted">Your agents are running but don't hold any SSH keys.</p>
        </>
      ) : (
        <>
          <h2>No agents found</h2>
          <p className="muted">
            Turn on the SSH agent in your password manager, then scan again. Agents in other places can be added in
            Settings.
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
