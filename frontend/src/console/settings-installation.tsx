import * as L from "../model/model";
import { table, tableRow } from "../ui/core";
import { card, ev, fact, pill, sealMissing, status } from "./pieces";
import { askConfirm, state } from "./store";
import { manageChange } from "./settings-actions";
import { manageNote } from "./settings-fields";
import * as server from "../query/server";

export function switchLine(
  name: string,
  label: string,
  current: { effective?: boolean; environment?: boolean },
  variable: string,
) {
  const next = !current.effective;
  const forced = !current.environment;
  return (
    <div className="setting-row" role="group" aria-label={label}>
      <span className="signal">{label}</span>
      {status(current.effective ? "ok" : "warn", current.effective ? "On" : "Off")}
      <div className="row">
        <span className="evidence grow">
          {forced
            ? "Forced off by the server setting " + variable + ". The page cannot turn them on."
            : current.effective
              ? "Allowed by the server and by this page."
              : "Turned off from this page. The server allows them."}
        </span>
        <button
          key={"switch:" + name}
          type="button"
          data-key={"switch:" + name}
          disabled={state.acting || (forced && next)}
          title={forced && next ? variable + " is false on the server" : undefined}
          onClick={() => {
            const body: Record<string, boolean> = {};
            body[name] = next;
            askConfirm(
              (next ? "Turn on " : "Turn off ") + name,
              next
                ? "The page allows " + name + ". The server setting can still force them off."
                : "The page turns " +
                    name +
                    " off until you turn them on again. This is a catalog revision.",
              next ? "Turn on" : "Turn off",
              () =>
                manageChange(
                  "/v1/operator/settings",
                  body,
                  label + (next ? " allowed by the page." : " turned off from the page."),
                ),
            );
          }}
        >
          {"Turn " + name + (next ? " on" : " off")}
        </button>
      </div>
    </div>
  );
}

export function installationCard() {
  const view = server.installation();
  const read = ev("installation");
  if (!view) {
    return card(
      "Installation",
      null,
      <p className="empty">
        {read === "unavailable"
          ? sealMissing()
            ? "Not available without the catalog seal key."
            : "Installation settings could not be read."
          : "Reading installation settings\u2026"}
      </p>,
    );
  }
  const rows = Array.isArray(view.settings) ? view.settings : [];
  const columns = [
    ["Setting", "mono"],
    ["Value", "wrap"],
    ["Source", ""],
  ];
  const retention =
    view.retention && typeof view.retention === "object" && !Array.isArray(view.retention)
      ? (view.retention as { failedAlertDays?: number; closedIncidentDays?: number })
      : {};
  return [
    manageNote(),
    card(
      "Installation",
      [
        <span className="grow" />,
        read === "current"
          ? null
          : pill("warn", L.evidenceNote(server.evidence().installation, Date.now())),
      ],
      <dl className="facts body">
        {fact("Runtime", typeof view.runtime === "string" ? view.runtime : "unknown")}
        {fact(
          "Version",
          <span className="mono">
            {typeof view.version === "string" ? view.version : "unspecified"}
          </span>,
        )}
        {fact(
          "Failed alerts kept",
          (typeof retention.failedAlertDays === "number" ? retention.failedAlertDays : 30) +
            " days",
        )}
        {fact(
          "Closed incidents kept",
          (typeof retention.closedIncidentDays === "number" ? retention.closedIncidentDays : 90) +
            " days",
        )}
      </dl>,
      <div className="rows">
        {view.checks && typeof view.checks === "object"
          ? switchLine(
              "checks",
              "Checks",
              view.checks as { effective?: boolean; environment?: boolean },
              "WATCHDOG_ENABLED",
            )
          : null}
        {view.alerts && typeof view.alerts === "object"
          ? switchLine(
              "alerts",
              "Alerts",
              view.alerts as { effective?: boolean; environment?: boolean },
              "ALERTS_ENABLED",
            )
          : null}
      </div>,
    ),
    card(
      "Read-only settings",
      [<span className="count">{String(rows.length)}</span>],
      <p className="card-note">
        Set in the server environment. A secret is shown only as set or not set.
      </p>,
      rows.length === 0 ? (
        <p className="empty">No setting list was returned.</p>
      ) : (
        table(
          columns,
          rows.map((row) => {
            const item = row && typeof row === "object" ? (row as Record<string, unknown>) : {};
            return tableRow(columns, [
              typeof item.name === "string" ? item.name : "",
              String(item.value ?? ""),
              typeof item.source === "string" ? item.source : "",
            ]);
          }),
        )
      ),
    ),
  ];
}
