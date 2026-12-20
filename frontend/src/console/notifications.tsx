import type { Delivery, FailedAlert, Overview } from "./types";
import * as L from "../model/model";
import { countPhrase, explain, notice, tableCells, table, icon, fieldValue } from "../ui/core";
import { card, chips, deliveryModel, ev, fact, kpi, pill, stamp, status } from "./pieces";
import {
  ATTEMPT_LIMIT,
  TRANSPORTS,
  act,
  actDetailed,
  askConfirm,
  refresh,
  sendTest,
  state,
  update,
} from "./store";
import { captureSessionOp, sessionOpCurrent } from "./session-op";
import * as server from "../query/server";

/* ---------------------------------------------------------------- */
/* Notifications                                                     */
/* ---------------------------------------------------------------- */

export const TRANSPORT_SHORT: Record<string, string> = {
  nip17: "Nostr DM",
  nostr: "Nostr",
  marmot: "Marmot group",
  telegram: "Telegram",
  webhook: "Webhook",
  email: "Email",
  secondary_webhook: "Secondary webhook",
};

export function transportName(value?: string) {
  return (value && TRANSPORT_SHORT[value]) || value || "destination";
}

export const DELIVERY_COLUMNS = [
  ["", "select"],
  ["Alert", "name"],
  ["Updated", "num optional-2"],
  ["Transport", "nowrap"],
  ["Outcome", ""],
  ["Relay evidence", "optional-2"],
  ["", "actions right"],
];

export const DELIVERY_FILTERS: Array<[string, string]> = [
  ["all", "All"],
  ["problem", "Needs attention"],
  ["accepted", "Accepted by relay"],
  ["test", "Test alerts"],
  ["dismissed", "Dismissed"],
];

/* Every stored attempt, and each terminal failure the attempt list no
     longer holds. A dismissed failure is listed only under Dismissed. */
export function deliveryRows() {
  const overview = server.overview();
  const failed: Record<string, FailedAlert> = {};
  for (const alert of server.failed()) failed[alert.id] = alert;
  const listed: Record<string, boolean> = {};
  const rows: Array<{
    row: Delivery;
    id: string;
    state: string;
    origin: ReturnType<typeof L.deliveryOrigin>;
    failed: FailedAlert | null;
    reason: string;
    updatedAt: number;
  }> = [];
  const add = (row: Delivery, stateName: string) => {
    const origin = L.deliveryOrigin(row, overview?.monitors, overview?.projects);
    rows.push({
      row,
      id: row.id,
      state: stateName,
      origin,
      failed: failed[row.id] || null,
      reason: row.lastError || failed[row.id]?.lastError || "",
      updatedAt: row.updatedAt || 0,
    });
  };
  const reconciled = L.reconcileDeliveryEvidence({
    attempts: server.evidence().deliveries,
    failures: server.evidence().failed,
    dismissed: server.evidence().dismissed,
    rows: server.deliveries(),
    failed: server.failed(),
    dismissedRows: server.dismissed(),
  });
  const decided: Record<string, string> = {};
  for (const item of reconciled.rows) decided[item.id] = item.state;
  if (server.evidence().deliveries.ok) {
    for (const row of server.deliveries()) {
      listed[row.id] = true;
      const stateName = decided[row.id] || row.state || "unknown";
      add(row, stateName);
    }
  }
  if (server.evidence().failed.ok) {
    for (const alert of server.failed()) {
      if (!listed[alert.id]) add(alert, decided[alert.id] || "failed");
    }
  }
  const dismissed =
    L.evidenceState(server.evidence().dismissed) === "current" ||
    L.evidenceState(server.evidence().dismissed) === "stale"
      ? server
          .dismissed()
          .filter((alert) => {
            if (L.evidenceState(server.evidence().failed) === "current" && failed[alert.id]) {
              return false;
            }
            return true;
          })
          .map((alert) => ({
            row: alert,
            id: alert.id,
            state:
              decided[alert.id] === "dismissed" ||
              (!decided[alert.id] && L.evidenceState(server.evidence().dismissed) === "current")
                ? "dismissed"
                : decided[alert.id] || "uncertain",
            origin: L.deliveryOrigin(alert, overview?.monitors, overview?.projects),
            failed: null,
            reason: alert.lastError || "",
            updatedAt: alert.updatedAt || 0,
          }))
      : [];
  const newest = (
    left: { updatedAt: number; id: string },
    right: { updatedAt: number; id: string },
  ) => right.updatedAt - left.updatedAt || String(left.id).localeCompare(String(right.id));
  return { rows: rows.sort(newest), dismissed: dismissed.sort(newest) };
}

export function deliveryMatches(item: { state: string; origin: { type: string } }, filter: string) {
  if (filter === "dismissed") return item.state === "dismissed";
  if (item.state === "dismissed") return false;
  if (filter === "problem")
    return /^(queued|retrying|failed|dead_letter|uncertain)$/.test(item.state);
  if (filter === "accepted") return item.state === "relay_accepted";
  if (filter === "test") return item.origin.type === "Test alert";
  return true;
}

export function deliveryDetail(item: {
  row: Delivery;
  state: string;
  origin: ReturnType<typeof L.deliveryOrigin>;
  reason: string;
}) {
  const row = item.row;
  const stage = L.deliveryStage(item.state, row.messageState, row.pushState);
  const raw = (value: string) => <span className="mono">{value || "none"}</span>;
  return (
    <div className="detail-panel">
      <dl className="facts span">
        {fact("Alert id", raw(row.id))}
        {fact("Kind", item.origin.type)}
        {fact(
          "Project",
          item.origin.project || <span className="muted">Not recorded for this alert</span>,
        )}
        {fact(
          "Incident",
          row.incidentId ? raw(row.incidentId) : <span className="muted">None recorded</span>,
        )}
        {fact(
          "Attempts",
          typeof row.attemptCount === "number" ? String(row.attemptCount) : "Not recorded",
        )}
        {fact("Outbox", [stage.outboxLabel, " ", raw(item.state)])}
        {fact("Application message", [
          stage.messageLabel,
          " ",
          row.messageState ? raw(row.messageState) : null,
        ])}
        {fact("Push trigger", [stage.pushLabel, " ", row.pushState ? raw(row.pushState) : null])}
        {fact("Device delivery", stage.deviceLabel)}
        {item.reason ? fact("Last error", [explain(item.reason), " ", raw(item.reason)]) : null}
      </dl>
    </div>
  );
}

export function dismissOlder() {
  const cutoff = Date.now() - 7 * L.DAY;
  const older = server.failed().filter((alert) => (alert.updatedAt || 0) <= cutoff);
  askConfirm(
    "Dismiss old failures",
    countPhrase(older.length, "failure", "failures") +
      " older than 7 days leave the badge. They stay under Dismissed and can be restored.",
    "Dismiss old failures",
    async () => {
      const op = captureSessionOp();
      const ids = older.map((alert) => alert.id);
      const started = Date.now();
      const outcome = await actDetailed(
        "Dismiss",
        "Old failures dismissed.",
        "/v1/outbox/failed/dismiss",
        { olderThanDays: 7 },
      );
      if (!sessionOpCurrent(op) || outcome !== "ok") return;
      await refresh(false);
      if (!sessionOpCurrent(op)) return;
      const dismissedRead = server.evidence().dismissed;
      const reconciled =
        L.evidenceState(dismissedRead) === "current" && dismissedRead.observedAt >= started;
      if (!reconciled) {
        update((draft) => {
          draft.undoIds = [];
          draft.message = [
            "bad",
            "The dismiss request was acknowledged, but the dismissed records could not be confirmed from a fresh read. Undo is not offered until those identities are known.",
          ];
        });
        return;
      }
      const dismissed = new Set(server.dismissed().map((alert) => alert.id));
      const confirmed = ids.filter((id) => dismissed.has(id));
      update((draft) => {
        draft.undoIds = confirmed;
        if (confirmed.length !== ids.length) {
          draft.message = [
            "bad",
            confirmed.length +
              " of " +
              ids.length +
              " older failures are confirmed dismissed. Undo restores only those confirmed records.",
          ];
        }
      });
    },
  );
}

export function dismissSelected(ids: string[]) {
  askConfirm(
    "Dismiss selected failures",
    countPhrase(ids.length, "selected failure leaves", "selected failures leave") +
      " the badge. They stay under Dismissed and can be restored.",
    "Dismiss selected",
    async () => {
      if (state.acting) return;
      const op = captureSessionOp();
      update((draft) => {
        draft.acting = true;
        draft.message = null;
      });
      const succeeded: string[] = [];
      const failed: string[] = [];
      const unknown: string[] = [];
      for (const id of ids) {
        if (!sessionOpCurrent(op)) return;
        const outcome = await actDetailed(
          "Dismiss",
          "Selected failures dismissed.",
          "/v1/outbox/" + encodeURIComponent(id) + "/ack",
          undefined,
          op,
        );
        if (outcome === "cancelled") return;
        if (outcome === "ok") succeeded.push(id);
        else if (outcome === "unknown") unknown.push(id);
        else failed.push(id);
      }
      if (!sessionOpCurrent(op)) return;
      update((draft) => {
        draft.undoIds = succeeded;
        for (const id of succeeded) delete draft.dismissPick[id];
        if (unknown.length) {
          draft.message = [
            "bad",
            succeeded.length +
              " dismissed, " +
              failed.length +
              " failed, " +
              unknown.length +
              " unconfirmed. Undo restores only the confirmed dismissals.",
          ];
        } else if (failed.length) {
          draft.message = [
            "bad",
            succeeded.length +
              " dismissed and " +
              failed.length +
              " failed. Undo restores only the confirmed dismissals.",
          ];
        } else if (succeeded.length) {
          draft.message = ["ok", "Selected failures dismissed."];
        }
      });
      try {
        await refresh(false);
      } finally {
        if (sessionOpCurrent(op)) {
          update((draft) => {
            draft.acting = false;
          });
        }
      }
    },
  );
}

export function deliverySummary(all: ReturnType<typeof deliveryRows>) {
  const now = Date.now();
  const posture = deliveryModel();
  const attempts = server.evidence().deliveries;
  const accepted = all.rows.filter((item) => item.state === "relay_accepted").length;
  const uncertain =
    all.rows.some((item) => item.state === "uncertain") || posture.label === "Uncertain";
  const dismissedCount = all.dismissed.filter((item) => item.state === "dismissed").length;
  const markUncertain = (cell: ReturnType<typeof L.countCell>) =>
    uncertain && cell.known
      ? { ...cell, kind: cell.kind === "bad" ? "bad" : "warn", note: cell.note || "not certain" }
      : cell;
  return (
    <div className="kpis compact" role="group" aria-label="Delivery summary">
      {kpi(
        "Queued or retrying",
        markUncertain(L.countCell(attempts, posture.active, now, { nonzero: "warn" })),
        posture.capped
          ? "in the latest " + server.deliveries().length + " attempts"
          : "in the outbox now",
      )}
      {kpi(
        "Terminal failures",
        markUncertain(L.countCell(server.evidence().failed, posture.failed, now)),
        "not dismissed",
      )}
      {kpi(
        "Accepted by relay",
        markUncertain(L.countCell(attempts, accepted, now, { nonzero: "", zero: "" })),
        "of " + countPhrase(server.deliveries().length, "stored attempt", "stored attempts"),
      )}
      {kpi(
        "Dismissed",
        markUncertain(
          L.countCell(
            server.evidence().dismissed,
            L.reportedCount(dismissedCount, server.failedCounts().dismissed).total,
            now,
            { nonzero: "", zero: "" },
          ),
        ),
        "kept 30 days, restorable",
      )}
      {kpi(
        "Device delivery",
        { known: false, value: "\u2014", kind: "", note: "Not observable" },
        "",
      )}
    </div>
  );
}

export function deliveryCard() {
  const all = deliveryRows();
  const filter = state.deliveryFilter;
  const pool = filter === "dismissed" ? all.dismissed : all.rows;
  const shown = pool.filter((item) => deliveryMatches(item, filter));
  const count = (id: string) =>
    (id === "dismissed" ? all.dismissed : all.rows).filter((item) => deliveryMatches(item, id))
      .length;
  const selectable = shown.filter((item) => item.failed);
  const picked = selectable.filter((item) => state.dismissPick[item.id]).map((item) => item.id);
  const cutoff = Date.now() - 7 * L.DAY;
  const old = server.failed().filter((alert) => (alert.updatedAt || 0) <= cutoff).length;
  const now = Date.now();
  const notes: string[] = [];
  const reconciled = L.reconcileDeliveryEvidence({
    attempts: server.evidence().deliveries,
    failures: server.evidence().failed,
    dismissed: server.evidence().dismissed,
    rows: server.deliveries(),
    failed: server.failed(),
    dismissedRows: server.dismissed(),
  });
  if (reconciled.uncertain) {
    notes.push("Delivery sources disagree or are incomplete. The current state is not certain.");
  }
  for (const [name, label] of [
    ["deliveries", "Attempt history"],
    ["failed", "Failure totals"],
    ["dismissed", "Dismissed failures"],
  ] as const) {
    const read = ev(name);
    if (read !== "current")
      notes.push(label + ": " + L.evidenceNote(server.evidence()[name], now).toLowerCase());
  }
  const nothingRead = !server.evidence().deliveries.ok && !server.evidence().failed.ok;
  const unlisted = L.reportedCount(server.failed().length, server.failedCounts().active);
  const rows = [];
  for (const item of shown) {
    const row = item.row;
    const open = Boolean(state.expandedDelivery[item.id]);
    const stage = L.deliveryStage(item.state, row.messageState, row.pushState);
    const id = encodeURIComponent(item.id);
    rows.push(
      <tr
        key={"delivery:" + item.id}
        className={open ? "open" : ""}
        data-key={"delivery:" + item.id}
      >
        {tableCells(DELIVERY_COLUMNS, [
          item.failed ? (
            <input
              key={"pick:" + item.id}
              type="checkbox"
              data-key={"pick:" + item.id}
              aria-label={"Select the failed alert for " + item.origin.name}
              checked={Boolean(state.dismissPick[item.id])}
              onChange={(event) => {
                const checked = event.target.checked;
                update((draft) => {
                  draft.dismissPick[item.id] = checked;
                });
              }}
            />
          ) : (
            ""
          ),
          [
            <button
              key={"delivery-toggle:" + item.id}
              className="disclosure"
              type="button"
              data-key={"delivery-toggle:" + item.id}
              aria-expanded={open ? "true" : "false"}
              aria-label={"Details of the alert for " + item.origin.name}
              onClick={() => {
                update((draft) => {
                  draft.expandedDelivery[item.id] = !open;
                });
              }}
            >
              {icon("chevron", "chev")}
              <span>{item.origin.name}</span>
            </button>,
            <span className="sub">
              {(item.origin.project || "Project not recorded") + " \u00b7 " + item.origin.type}
            </span>,
          ],
          row.updatedAt ? stamp(row.updatedAt) : "\u2014",
          transportName(row.destination),
          [
            status(L.deliveryKind(item.state), stage.outboxLabel),
            item.reason && item.state !== "relay_accepted" ? (
              <span className="sub">{explain(item.reason)}</span>
            ) : null,
          ],
          <dl className="stages">
            <dt>Message</dt>
            <dd>{stage.messageLabel}</dd>
            <dt>Push</dt>
            <dd>{stage.pushLabel}</dd>
          </dl>,
          item.state === "dismissed" ? (
            <button
              key={"restore:" + item.id}
              type="button"
              data-key={"restore:" + item.id}
              disabled={state.acting}
              onClick={() =>
                act(
                  "Restore",
                  "The failure is back in Needs attention.",
                  "/v1/outbox/" + id + "/restore",
                )
              }
            >
              Restore
            </button>
          ) : item.failed ? (
            [
              <button
                key={"retry:" + item.id}
                type="button"
                data-key={"retry:" + item.id}
                disabled={state.acting}
                onClick={() =>
                  act(
                    "Retry",
                    "Alert queued again. It returns to this list if delivery fails again.",
                    "/v1/outbox/" + id + "/retry",
                  )
                }
              >
                Retry
              </button>,
              <button
                key={"dismiss:" + item.id}
                type="button"
                data-key={"dismiss:" + item.id}
                disabled={state.acting}
                onClick={() =>
                  act(
                    "Dismiss",
                    "Dismissed. It stays under Dismissed and is removed 30 days after it failed.",
                    "/v1/outbox/" + id + "/ack",
                  )
                }
              >
                Dismiss
              </button>,
            ]
          ) : (
            ""
          ),
        ])}
      </tr>,
    );
    if (open) {
      rows.push(
        <tr
          key={"delivery-detail:" + item.id}
          className="detail"
          data-key={"delivery-detail:" + item.id}
        >
          <td colSpan={DELIVERY_COLUMNS.length}>{deliveryDetail(item)}</td>
        </tr>,
      );
    }
  }
  return card(
    "Delivery evidence",
    [
      <span className="count">
        {shown.length === pool.length ? String(pool.length) : shown.length + " of " + pool.length}
      </span>,
      <span className="grow" />,
      notes.length ? pill("warn", notes.join(" \u00b7 ")) : null,
    ],
    <p className="card-note">
      {"Each row is one stored outbox attempt. Relay acceptance is not phone delivery: whether a device showed the alert cannot be observed from here." +
        (server.deliveries().length >= ATTEMPT_LIMIT
          ? " The server lists the latest " +
            server.deliveries().length +
            " attempts. Older ones are not shown."
          : "") +
        (unlisted.truncated
          ? " " + unlisted.shown + " of " + unlisted.total + " terminal failures are listed."
          : "")}
    </p>,
    <div className="toolbar">
      {chips(
        "Filter deliveries",
        "delivery-chip:",
        DELIVERY_FILTERS.map(([id, label]) => [id, label, count(id)]),
        filter,
        (id) => {
          update((draft) => {
            draft.deliveryFilter = id;
          });
        },
      )}
    </div>,
    filter !== "dismissed" && server.evidence().failed.ok && server.failed().length > 0 ? (
      <div className="selection-bar">
        <span role="status">
          {picked.length
            ? countPhrase(picked.length, "failure", "failures") + " selected"
            : "Select failed alerts to dismiss them together."}
        </span>
        <span className="grow" />
        {selectable.length > 1 ? (
          <button
            key={"pick-all"}
            type="button"
            className="quiet"
            data-key="pick-all"
            onClick={() => {
              const next = picked.length !== selectable.length;
              update((draft) => {
                draft.dismissPick = {};
                if (next) for (const item of selectable) draft.dismissPick[item.id] = true;
              });
            }}
          >
            {picked.length === selectable.length
              ? "Clear selection"
              : "Select all " + selectable.length + " failed"}
          </button>
        ) : null}
        <button
          key={"dismiss-selected"}
          type="button"
          data-key="dismiss-selected"
          disabled={state.acting || picked.length === 0}
          title={picked.length === 0 ? "Select at least one failed alert first" : undefined}
          onClick={() => dismissSelected(picked)}
        >
          Dismiss selected
        </button>
        <button
          key={"dismiss-old"}
          type="button"
          data-key="dismiss-old"
          disabled={state.acting || old === 0}
          title={old === 0 ? "No failure is older than 7 days" : undefined}
          onClick={dismissOlder}
        >
          Dismiss older than 7 days
        </button>
      </div>
    ) : null,
    rows.length === 0 ? (
      <p className="empty">
        {nothingRead
          ? ev("deliveries") === "loading"
            ? "Reading delivery evidence\u2026"
            : "Delivery evidence could not be read. An empty list is not proof that nothing failed."
          : filter === "dismissed" && !server.evidence().dismissed.ok
            ? "Dismissed failures could not be read."
            : pool.length === 0
              ? filter === "dismissed"
                ? "No failure is dismissed."
                : "No delivery attempt is stored in the outbox."
              : "No delivery matches this filter."}
      </p>
    ) : (
      table(DELIVERY_COLUMNS, rows)
    ),
    !server.evidence().deliveries.ok && server.evidence().failed.ok && rows.length ? (
      <p className="card-foot">
        Attempt history could not be read. Only terminal failures are listed.
      </p>
    ) : null,
  );
}

export function testCard(overview: Overview) {
  const choose = (key: string, name: string, options: Array<[string, string]>, current: string) => (
    <label className="field">
      {name}
      <select
        key={"test-" + key}
        data-key={"test-" + key}
        onChange={(event) => {
          const value = fieldValue(event);
          update((draft) => {
            draft.test[key === "project" ? "projectId" : "transport"] = value;
          });
        }}
      >
        {options.map(([value, label]) => (
          <option value={value} selected={value === current}>
            {label}
          </option>
        ))}
      </select>
    </label>
  );
  return card(
    "Send a test alert",
    null,
    <p className="card-note">
      Sends one real alert through the chosen channel. A failed test does not start ordinary checks
      and does not change the catalog. A project may send three an hour.
    </p>,
    <form
      className="form-panel"
      onSubmit={(event) => {
        event.preventDefault();
        sendTest();
      }}
    >
      {state.test.result ? notice(state.test.result[0], state.test.result[1]) : null}
      <div className="form-grid">
        {choose(
          "project",
          "Project",
          overview.projects.map((item) => [item.id, item.name || item.id] as [string, string]),
          state.test.projectId,
        )}
        {choose("transport", "Send through", TRANSPORTS, state.test.transport)}
      </div>
      <div className="form-actions">
        <button
          key={"test-send"}
          className="primary"
          type="submit"
          data-key="test-send"
          disabled={state.test.sending || overview.projects.length === 0}
        >
          Send test alert
        </button>
        {state.test.sending ? (
          <span className="small muted" role="status">
            Sending…
          </span>
        ) : null}
      </div>
    </form>,
  );
}
