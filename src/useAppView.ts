import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage, type AppView } from "./api";

/** One full turn of the refresh ring (see .btn--refresh in styles.css). */
const MIN_REFRESH_INDICATOR_MS = 1000;

/**
 * `refreshing` is on while a refresh runs, held for at least one ring turn so
 * fast refreshes don't flicker. Back-to-back refreshes keep it on continuously.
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

export function useAppView() {
  const [appView, setAppView] = useState<AppView | null>(null);
  const [warning, setWarning] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { refreshing, begin, end } = useRefreshIndicator();

  const inFlight = useRef(false);
  const refresh = useCallback(async () => {
    if (inFlight.current) return;
    inFlight.current = true;
    begin();
    try {
      setAppView(await api.refresh());
      setError(null);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      inFlight.current = false;
      end();
    }
  }, [begin, end]);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      const [initial, settingsWarning] = await Promise.all([api.getView(), api.getSettingsWarning()]);
      if (cancelled) return;
      setWarning(settingsWarning);
      if (initial.prefs.refresh_on_launch) {
        // Stay in the loading state during the launch check, rather than
        // showing "not checked yet"; fall back to the saved state if it fails.
        await refresh();
        if (!cancelled) setAppView((current) => current ?? initial);
      } else {
        setAppView(initial);
      }
    })().catch((e) => {
      if (!cancelled) setError(errorMessage(e));
    });
    return () => {
      cancelled = true;
    };
  }, [refresh]);

  /** Apply a view returned by a command. */
  const apply = useCallback((next: AppView) => setAppView(next), []);

  return {
    appView,
    apply,
    refreshing,
    refresh,
    warning,
    dismissWarning: () => setWarning(null),
    error,
    dismissError: () => setError(null),
  };
}
