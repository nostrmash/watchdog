import { update, useOperator } from "./operator";

export function ConfirmDialog() {
  const { state } = useOperator();
  const pending = state.confirm;
  if (!pending) return null;
  const close = () => {
    update((draft) => {
      draft.confirm = null;
      draft.focusReturn = draft.confirmReturn;
    });
  };
  return (
    <dialog
      id="confirm-dialog"
      className="confirm"
      role="alertdialog"
      aria-modal="true"
      aria-labelledby="confirm-title"
      aria-describedby="confirm-body"
      onCancel={(event) => {
        event.preventDefault();
        close();
      }}
    >
      <h2 id="confirm-title">{pending.title}</h2>
      <p id="confirm-body">{pending.body}</p>
      <div className="row">
        <button key={"confirm-cancel"} type="button" data-key="confirm-cancel" onClick={close}>
          Cancel
        </button>
        <button
          key={"confirm-accept"}
          type="button"
          className="danger"
          data-key="confirm-accept"
          onClick={() => {
            const action = pending.action;
            close();
            action();
          }}
        >
          {pending.label}
        </button>
      </div>
    </dialog>
  );
}
