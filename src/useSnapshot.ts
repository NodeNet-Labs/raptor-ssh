import { useCallback, useEffect, useState } from "react";
import { api, errorMessage, onSnapshot, type Snapshot } from "./api";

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

  const refresh = useCallback(async () => {
    setRefreshing(true);
    try {
      setSnapshot(await api.refresh());
      setError(null);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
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
