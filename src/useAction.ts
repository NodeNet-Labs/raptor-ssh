import { useState } from "react";
import { errorMessage, type State } from "./api";

/**
 * Runs a backend command, tracking busy state and the error message to
 * show. `run` resolves to the new state, or null if the action failed.
 */
export function useAction(apply: (state: State) => void) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function run(action: () => Promise<State>): Promise<State | null> {
    setBusy(true);
    setError(null);
    try {
      const state = await action();
      apply(state);
      if (state.last_error) {
        setError(state.last_error);
        return null;
      }
      return state;
    } catch (e) {
      setError(errorMessage(e));
      return null;
    } finally {
      setBusy(false);
    }
  }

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
