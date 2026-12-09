import { useEffect, useId, useRef, type ReactNode } from "react";

interface Props {
  title: string;
  onClose: () => void;
  /** Close when clicking the dimmed backdrop (off for forms with edits). */
  closeOnBackdrop?: boolean;
  className?: string;
  children: ReactNode;
}

/**
 * Modal built on the native <dialog>: showModal() gives us the backdrop,
 * focus trapping and Esc. Render it to open it; unmount it to close it.
 */
export function Dialog({ title, onClose, closeOnBackdrop = false, className, children }: Props) {
  const ref = useRef<HTMLDialogElement>(null);
  const pressedOnBackdrop = useRef(false);
  const titleId = useId();

  useEffect(() => {
    const dialog = ref.current;
    // Guard for StrictMode's double effect; closing is done by unmounting.
    if (!dialog || dialog.open) return;
    dialog.showModal();
    // showModal() moves focus itself, so React's autoFocus (which runs
    // earlier) is lost; mark the field to focus with data-autofocus instead.
    dialog.querySelector<HTMLElement>("[data-autofocus]")?.focus();
  }, []);

  return (
    <dialog
      ref={ref}
      className={["dialog", className].filter(Boolean).join(" ")}
      aria-labelledby={titleId}
      onCancel={(e) => {
        // Esc: let the parent unmount us instead of the browser closing it.
        e.preventDefault();
        onClose();
      }}
      // Only a click that both starts and ends on the backdrop closes, so
      // selecting text in an input and releasing outside doesn't.
      onMouseDown={(e) => {
        pressedOnBackdrop.current = e.target === e.currentTarget;
      }}
      onClick={(e) => {
        if (closeOnBackdrop && pressedOnBackdrop.current && e.target === e.currentTarget) onClose();
      }}
    >
      {/* A modal makes the top bar inert, and macOS has no other title bar to drag. */}
      <header className="dialog__header" data-tauri-drag-region="deep">
        <h2 id={titleId} className="dialog__title">
          {title}
        </h2>
        <button type="button" className="icon-btn" onClick={onClose} aria-label="Close">
          ×
        </button>
      </header>
      {children}
    </dialog>
  );
}
