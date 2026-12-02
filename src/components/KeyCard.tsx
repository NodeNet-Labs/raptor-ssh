import type { KeyView } from "../api";
import { algorithmLabel, connectionTarget, keyTitle, shortFingerprint } from "../format";

interface Props {
  view: KeyView;
  /** Opens the key dialog; the card is a button when set. */
  onOpen?: () => void;
}

export function KeyCard({ view, onOpen }: Props) {
  const { key, config, sockets, last_seen } = view;
  const online = sockets.length > 0;
  const target = config ? connectionTarget(config) : null;

  const source = online
    ? sockets.map((s) => s.name).join(", ")
    : last_seen
      ? `Last seen in ${last_seen.name}`
      : "Offline";

  const className = ["card", config ? "" : "card--new", onOpen ? "card--clickable" : ""]
    .filter(Boolean)
    .join(" ");

  const body = (
    <>
      <div className="card__head">
        <h3 className="card__title">{keyTitle(view)}</h3>
        <span
          className={`dot ${online ? "dot--online" : "dot--offline"}`}
          title={online ? "Online" : "Offline"}
          aria-label={online ? "Online" : "Offline"}
        />
      </div>

      {config ? (
        <>
          <p className="card__cmd mono">ssh {config.host}</p>
          {target && <p className="card__target mono">{target}</p>}
        </>
      ) : (
        <p className="card__hint">Not configured — click to set up</p>
      )}

      <p className={`card__source ${online ? "" : "card__source--offline"}`}>{source}</p>
      {config && key.comment && <p className="card__comment">{key.comment}</p>}

      <div className="card__meta">
        <span className="badge">{algorithmLabel(key.algorithm)}</span>
        <span className="mono" title={key.fingerprint}>
          {shortFingerprint(key.fingerprint)}
        </span>
      </div>
    </>
  );

  return onOpen ? (
    <button type="button" className={className} onClick={onOpen}>
      {body}
    </button>
  ) : (
    <div className={className}>{body}</div>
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
