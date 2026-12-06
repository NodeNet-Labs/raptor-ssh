import { useCallback, useState } from "react";
import { errorMessage, type AppView } from "./api";

/**
 * Runs a backend command that returns a view, tracking busy state and
 * the error message to show. `run` resolves to the new view, or null
 * if it failed.
 */
export function useAction(apply: (appView: AppView) => void) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const run = useCallback(
    async (action: () => Promise<AppView>): Promise<AppView | null> => {
      setBusy(true);
      setError(null);
      try {
        const appView = await action();
        apply(appView);
        return appView;
      } catch (e) {
        setError(errorMessage(e));
        return null;
      } finally {
        setBusy(false);
      }
    },
    [apply],
  );

  return { busy, error, setError, run };
}

/** Props for inputs holding hostnames, paths and option names: macOS
 * WebKit would otherwise capitalize and autocorrect them. */
export const technicalInput = {
  autoCapitalize: "off",
  autoCorrect: "off",
  autoComplete: "off",
  spellCheck: false,
} as const;
