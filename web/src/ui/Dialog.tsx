import { type ReactNode, useEffect, useRef } from "react";

/**
 * A modal dialog. It opens when it mounts, Escape calls `onClose` (the owner
 * unmounts it), and focus goes back to the element that had it when it closes.
 */
export function Dialog({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);

  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    dialog.showModal();
    return () => {
      dialog.close();
      opener?.focus();
    };
  }, []);

  return (
    <dialog
      ref={ref}
      aria-label={title}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
      className="m-auto w-[min(30rem,calc(100vw-2rem))] max-h-[calc(100dvh-2rem)] overflow-auto rounded-[14px] border-0 bg-surface p-5 text-ink shadow-panel backdrop:bg-scrim"
    >
      <h2 className="text-md font-bold">{title}</h2>
      {children}
    </dialog>
  );
}
