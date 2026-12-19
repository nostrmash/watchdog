import { render, state } from "./store";

export function ConfirmDialog() {
  const pending = state.confirm;
  if (!pending) return null;
  const close = () => {
    state.confirm = null;
    state.focusReturn = state.confirmReturn;
    render();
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
