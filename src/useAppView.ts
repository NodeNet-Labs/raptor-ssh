import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage, onRefreshStarted, onView, type AppView } from "./api";

/** One full turn of the refresh ring (see .btn--refresh in styles.css). */
const MIN_REFRESH_INDICATOR_MS = 1000;

/** The older of two views never replaces the newer one at startup. */
function newer(current: AppView | null, incoming: AppView | null): AppView | null {
  if (!incoming) return current;
  if (current && (current.refreshed_at ?? -1) > (incoming.refreshed_at ?? -1)) return current;
  return incoming;
}

/**
 * `refreshing` follows the backend: on while any socket check runs (button,
 * launch and window focus if enabled, socket edits), held for at least one
 * ring turn so fast refreshes don't flicker. Back-to-back refreshes keep it on continuously.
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

  useEffect(() => {
    let cancelled = false;
    const unlisteners: (() => void)[] = [];

    (async () => {
      // Subscribe first so the launch refresh can't slip between the calls.
      const stops = await Promise.all([
        onRefreshStarted(() => {
          if (!cancelled) begin();
        }),
        onView((next) => {
          if (cancelled) return;
          setAppView(next);
          end();
        }),
      ]);
      if (cancelled) return stops.forEach((stop) => stop());
      unlisteners.push(...stops);

      const [initial, settingsWarning] = await Promise.all([
        api.getView(),
        api.getSettingsWarning(),
      ]);
      if (cancelled) return;
      setAppView((current) => newer(current, initial));
      setWarning(settingsWarning);
    })().catch((e) => {
      if (!cancelled) setError(errorMessage(e));
    });

    return () => {
      cancelled = true;
      unlisteners.forEach((stop) => stop());
    };
  }, [begin, end]);

  const inFlight = useRef(false);
  const refresh = useCallback(async () => {
    if (inFlight.current) return;
    inFlight.current = true;
    begin(); // immediate feedback; the backend's events follow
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

  /** Apply a view returned by a command (the event carries the same one). */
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
