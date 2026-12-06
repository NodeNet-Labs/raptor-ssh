import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage, type State } from "./api";

/** One full turn of the refresh ring (see .btn--refresh in styles.css). */
const MIN_REFRESH_INDICATOR_MS = 1000;

/**
 * `refreshing` is on while a scan runs, held for at least one ring turn so
 * fast scans don't flicker. Back-to-back scans keep it on continuously.
 */
function useRefreshIndicator() {
  const [refreshing, setRefreshing] = useState(false);
  const startedAt = useRef<number | null>(null);
  const stopTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  const begin = useCallback(() => {
    clearTimeout(stopTimer.current);
    startedAt.current ??= performance.now();
    setRefreshing(true);
  }, []);

  const end = useCallback(() => {
    if (startedAt.current === null) return;
    const remaining = MIN_REFRESH_INDICATOR_MS - (performance.now() - startedAt.current);
    clearTimeout(stopTimer.current);
    stopTimer.current = setTimeout(() => {
      startedAt.current = null;
      setRefreshing(false);
    }, Math.max(0, remaining));
  }, []);

  useEffect(() => () => clearTimeout(stopTimer.current), []);

  return { refreshing, begin, end };
}

export function useAppState() {
  const [state, setState] = useState<State | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { refreshing: scanning, begin, end } = useRefreshIndicator();

  const inFlight = useRef(false);
  const scan = useCallback(async () => {
    if (inFlight.current) return;
    inFlight.current = true;
    begin();
    try {
      const next = await api.scan();
      setState(next);
      setError(next.last_error);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      inFlight.current = false;
      end();
    }
  }, [begin, end]);

  // Scan at launch. Until it returns, the app shows its loading state; a
  // scan with unusable settings returns them without asking any agent.
  useEffect(() => {
    scan();
  }, [scan]);

  return {
    state,
    /** Apply a state returned by a command. */
    apply: setState,
    scanning,
    scan,
    error,
    dismissError: () => setError(null),
  };
}
