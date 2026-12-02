import { useEffect, useRef, useState, type RefObject } from "react";

interface CopyButtonProps {
  text: string;
  /** Selected if the clipboard is unavailable, so ⌘C still works. */
  selectRef?: RefObject<HTMLElement | null>;
}

export function CopyButton({ text, selectRef }: CopyButtonProps) {
  const [state, setState] = useState<"idle" | "copied" | "failed">("idle");
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);

  async function copy() {
    clearTimeout(timer.current);
    try {
      await navigator.clipboard.writeText(text);
      setState("copied");
    } catch {
      const el = selectRef?.current;
      if (el) window.getSelection()?.selectAllChildren(el);
      setState("failed");
    }
    timer.current = setTimeout(() => setState("idle"), 2000);
  }

  return (
    <button type="button" className="btn btn--small" onClick={copy}>
      {state === "copied" ? "Copied" : state === "failed" ? "Press ⌘C" : "Copy"}
    </button>
  );
}

/** A one-line monospace value with a Copy button beside it. */
export function Snippet({ text }: { text: string }) {
  const ref = useRef<HTMLElement>(null);
  return (
    <div className="snippet">
      <code ref={ref} className="snippet__text">
        {text}
      </code>
      <CopyButton text={text} selectRef={ref} />
    </div>
  );
}
