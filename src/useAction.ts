import { useCallback, useState } from "react";
import { errorMessage, type Snapshot } from "./api";

/**
 * Runs a backend command that returns a snapshot, tracking busy state and
 * the error message to show. `run` resolves to whether it succeeded.
 */
export function useAction(apply: (snapshot: Snapshot) => void) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const run = useCallback(
    async (action: () => Promise<Snapshot>): Promise<boolean> => {
      setBusy(true);
      setError(null);
      try {
        apply(await action());
        return true;
      } catch (e) {
        setError(errorMessage(e));
        return false;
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
