import { ConfirmAlert } from "../ui/primitives";
import { update, useOperator } from "./operator";

export function ConfirmDialog() {
  const { state } = useOperator();
  const pending = state.confirm;
  const close = () => {
    update((draft) => {
      draft.confirm = null;
      draft.focusReturn = draft.confirmReturn;
    });
  };
  return (
    <ConfirmAlert
      open={Boolean(pending)}
      title={pending?.title || ""}
      body={pending?.body || ""}
      label={pending?.label || "Confirm"}
      onCancel={close}
      onAccept={() => {
        const action = pending?.action;
        close();
        action?.();
      }}
    />
  );
}
