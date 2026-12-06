import { algorithmLabel, keyType, shortFingerprint, type KeyEntry } from "../format";

interface Props {
  entry: KeyEntry;
  onOpen: () => void;
}

export function KeyCard({ entry, onOpen }: Props) {
  const { hosts, sockets } = entry;
  const online = sockets.length > 0;

  return (
    <button type="button" className={`card card--clickable${hosts ? "" : " card--new"}`} onClick={onOpen}>
      <div className="card__head">
        <h3 className="card__title">{entry.name || "Unnamed key"}</h3>
        <span
          className={`dot ${online ? "dot--online" : "dot--offline"}`}
          title={online ? "Online" : "Offline"}
          aria-label={online ? "Online" : "Offline"}
        />
      </div>

      {hosts === null ? (
        <p className="card__hint">Not saved — click to set up</p>
      ) : hosts.length === 0 ? (
        <p className="card__hint">No hosts yet</p>
      ) : (
        hosts.map((host) => (
          <p key={host.alias} className="card__cmd mono">
            ssh {host.alias}
          </p>
        ))
      )}

      <p className={`card__source ${online ? "" : "card__source--offline"}`}>
        {online ? sockets.map((socket) => socket.label).join(", ") : "Offline"}
      </p>

      <div className="card__meta">
        <span className="badge">{algorithmLabel(keyType(entry.publicKeyLine))}</span>
        <span className="mono" title={entry.fingerprint}>
          {shortFingerprint(entry.fingerprint)}
        </span>
      </div>
    </button>
  );
}

export function KeyCardSkeleton() {
  return (
    <div className="card card--skeleton" aria-hidden="true">
      <div className="skeleton skeleton--title" />
      <div className="skeleton" />
      <div className="skeleton skeleton--short" />
      <div className="skeleton skeleton--short" />
    </div>
  );
}
