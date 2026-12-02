import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage, onSnapshot, type Snapshot } from "./api";

/** One full turn of the refresh ring (see .btn--refresh in styles.css). */
const MIN_REFRESH_INDICATOR_MS = 1000;

/** The older of two snapshots never replaces the newer one at startup. */
function newer(current: Snapshot | null, incoming: Snapshot): Snapshot {
  if (current && (current.refreshed_at ?? -1) > (incoming.refreshed_at ?? -1)) return current;
  return incoming;
}

export function useSnapshot() {
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [warning, setWarning] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [refreshing, setRefreshing] = useState(false);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;

    (async () => {
      // Subscribe first so the launch refresh can't slip between the two calls.
      const stop = await onSnapshot((next) => {
        if (!cancelled) setSnapshot(next);
      });
      if (cancelled) return stop();
      unlisten = stop;

      const [initial, settingsWarning] = await Promise.all([
        api.getSnapshot(),
        api.getSettingsWarning(),
      ]);
      if (cancelled) return;
      setSnapshot((current) => newer(current, initial));
      setWarning(settingsWarning);
    })().catch((e) => {
      if (!cancelled) setError(errorMessage(e));
    });

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  const inFlight = useRef(false);
  const refresh = useCallback(async () => {
    if (inFlight.current) return;
    inFlight.current = true;
    setRefreshing(true);
    const started = performance.now();
    try {
      setSnapshot(await api.refresh());
      setError(null);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      // Refreshes are often near-instant; keep the indicator up long enough
      // to read as "refreshed" rather than a flicker. Data is already applied.
      const remaining = MIN_REFRESH_INDICATOR_MS - (performance.now() - started);
      if (remaining > 0) await new Promise((r) => setTimeout(r, remaining));
      inFlight.current = false;
      setRefreshing(false);
    }
  }, []);

  return {
    snapshot,
    refreshing,
    refresh,
    warning,
    dismissWarning: () => setWarning(null),
    error,
    dismissError: () => setError(null),
  };
}
