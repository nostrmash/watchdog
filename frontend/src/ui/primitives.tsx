import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Dialog } from "@base-ui/react/dialog";
import { useEffect, type ReactNode } from "react";

/* Base UI marks WebKit VoiceOver focus guards as unnamed buttons. Give those
   sentinels a name so the trap stays usable and the control is announced. */
function useNamedFocusGuards(open: boolean) {
  useEffect(() => {
    if (!open) return;
    const nameGuards = () => {
      for (const node of document.querySelectorAll("[data-base-ui-focus-guard]")) {
        if (!node.getAttribute("aria-label")) {
          node.setAttribute("aria-label", "Dialog focus boundary");
        }
      }
    };
    nameGuards();
    const observer = new MutationObserver(nameGuards);
    observer.observe(document.body, { childList: true, subtree: true });
    return () => observer.disconnect();
  }, [open]);
}

export function ConfirmAlert({
  open,
  title,
  body,
  label,
  onCancel,
  onAccept,
}: {
  open: boolean;
  title: string;
  body: string;
  label: string;
  onCancel: () => void;
  onAccept: () => void;
}) {
  useNamedFocusGuards(open);
  return (
    <AlertDialog.Root
      open={open}
      onOpenChange={(next) => {
        if (!next) onCancel();
      }}
    >
      <AlertDialog.Portal>
        <AlertDialog.Backdrop className="confirm-backdrop" />
        <AlertDialog.Popup
          id="confirm-dialog"
          className="confirm"
          role="alertdialog"
          aria-modal="true"
          initialFocus={() =>
            document.querySelector('[data-key="confirm-cancel"]') as HTMLElement | null
          }
        >
          <AlertDialog.Title id="confirm-title">{title}</AlertDialog.Title>
          <AlertDialog.Description id="confirm-body">{body}</AlertDialog.Description>
          <div className="row">
            <AlertDialog.Close data-key="confirm-cancel" onClick={onCancel}>
              Cancel
            </AlertDialog.Close>
            <button type="button" className="danger" data-key="confirm-accept" onClick={onAccept}>
              {label}
            </button>
          </div>
        </AlertDialog.Popup>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}

export function Sheet({
  open,
  title,
  onClose,
  children,
}: {
  open: boolean;
  title: string;
  onClose: () => void;
  children: ReactNode;
}) {
  useNamedFocusGuards(open);
  return (
    <Dialog.Root
      open={open}
      onOpenChange={(next) => {
        if (!next) onClose();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop className="confirm-backdrop" />
        <Dialog.Popup className="sheet" aria-modal="true">
          <div className="sheet-head">
            <Dialog.Title>{title}</Dialog.Title>
            <Dialog.Close data-key="sheet-close">Close</Dialog.Close>
          </div>
          {children}
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
