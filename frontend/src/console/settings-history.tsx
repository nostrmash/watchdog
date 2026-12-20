import { tableCells, table } from "../ui/core";
import { card, stamp, status } from "./pieces";
import { askConfirm, state, update } from "./store";
import { manageChange, showHistory } from "./settings-actions";
import { catalogGate, catalogStale, manageField, manageNote } from "./settings-fields";

export function historyCard() {
  const gate = catalogGate("Catalog revisions");
  if (gate) return [manageNote(), gate];
  const layer = state.manage.layer || {};
  const removed = Array.isArray(layer.removedMonitors) ? layer.removedMonitors : [];
  const draft = state.manage.draft;
  const columns = [
    ["Revision", "num"],
    ["Published", "num"],
    ["Author", ""],
    ["Hash", "mono optional"],
    ["", "actions right"],
  ];
  return [
    manageNote(),
    card(
      "Catalog revisions",
      [
        <span className="count">{String(state.manage.revisions.length)}</span>,
        <span className="grow" />,
        catalogStale(),
      ],
      state.manage.revisions.length === 0 ? (
        <p className="empty">No catalog revision is stored.</p>
      ) : (
        table(
          columns,
          state.manage.revisions.map((row) => (
            <tr key={"revision:" + String(row.id)} data-key={"revision:" + String(row.id)}>
              {tableCells(columns, [
                String(row.id),
                stamp(row.at),
                typeof row.author === "string" ? row.author : "\u2014",
                typeof row.hash === "string" ? (
                  <span title={row.hash}>{row.hash.slice(0, 12)}</span>
                ) : (
                  "\u2014"
                ),
                row.id === (state.manage.observedRevision ?? state.manage.revision) ? (
                  status("ok", "Current")
                ) : (
                  <button
                    key={"rollback:" + row.id}
                    type="button"
                    data-key={"rollback:" + row.id}
                    disabled={state.acting}
                    onClick={() =>
                      askConfirm(
                        "Roll back to revision " + row.id,
                        "The running catalog updates on the next cycle.",
                        "Roll back",
                        () =>
                          manageChange(
                            "/v1/catalog/rollback",
                            { revision: row.id },
                            "Rolled back to revision " +
                              row.id +
                              ". The running catalog updates on the next cycle.",
                          ),
                      )
                    }
                  >
                    Roll back
                  </button>
                ),
              ])}
            </tr>
          )),
        )
      ),
    ),
    card(
      "Archived monitor history",
      null,
      <p className="card-note">A removed monitor keeps the checks already stored for its id.</p>,
      <form
        className="form-panel"
        onSubmit={(event) => {
          event.preventDefault();
          showHistory(draft.archiveId || "");
        }}
      >
        {removed.length ? (
          <div className="row">
            <span className="small muted">Removed:</span>
            {removed.map((item) => {
              const id = typeof item === "string" ? item : item.id || "";
              return (
                <button
                  key={"archive:" + id}
                  type="button"
                  className="chip"
                  data-key={"archive:" + id}
                  onClick={() => {
                    update((next) => {
                      next.manage.draft.archiveId = id;
                    });
                    showHistory(id);
                  }}
                >
                  {id}
                </button>
              );
            })}
          </div>
        ) : null}
        <div className="row">
          {manageField("archiveId", "Monitor id")}
          <button type="submit" disabled={state.acting}>
            Show history
          </button>
        </div>
        {state.manage.archiveText ? (
          <p className="small wrap" role="status">
            {state.manage.archiveText}
          </p>
        ) : null}
      </form>,
    ),
  ];
}
