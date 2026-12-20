import type { Monitor } from "./types";
import type { Overview } from "./types";
import type { TransportPayload } from "../model/types";
import * as L from "../model/model";
import { countPhrase, tableRow, table } from "../ui/core";
import { transportName } from "./notifications";
import { card, ev, pill, revisionDrift, since, stamp, status } from "./pieces";
import { monitorName, projectName, state } from "./store";
import * as server from "../query/server";

/* ---------------------------------------------------------------- */
/* System                                                            */
/* ---------------------------------------------------------------- */

export const CSP_SOURCE: Record<string, string> = {
  edge: "A script added by the network edge in front of this server",
  injected: "An inline script that this server did not send",
  inline: "An inline script or style",
  eval: "Code evaluated from a string",
  data: "A data: resource",
  extension: "A browser extension",
  "same-origin": "A resource on this server outside the policy",
  "other-origin": "A resource on another origin",
  unknown: "An unidentified source",
};

export function cspCard() {
  const list = document.watchdogCsp || [];
  const columns = [
    ["Directive", "mono"],
    ["Blocked", ""],
    ["Source", ""],
    ["Times", "num right"],
  ];
  const edge = list.some((item) => item.source === "edge" || item.source === "injected");
  return card(
    "Browser security policy",
    [
      <span className="grow" />,
      list.length
        ? pill("warn", countPhrase(list.length, "blocked source", "blocked sources"))
        : pill("ok", "No violation in this session"),
    ],
    <p className="card-note">
      This page allows only its own theme boot script, by hash, and the same-origin console files.
      Anything else is blocked and counted here by directive and category. Addresses and script text
      are never recorded.
    </p>,
    list.length === 0
      ? null
      : table(
          columns,
          list.map((item) =>
            tableRow(columns, [
              item.directive,
              item.blocked === "blocked" ? "Resource" : item.blocked,
              CSP_SOURCE[item.source] || CSP_SOURCE.unknown,
              String(item.count),
            ]),
          ),
        ),
    edge ? (
      <p className="card-foot">
        The policy blocked a script that was added between this server and the browser, which is the
        policy working. The console is not affected. To stop the report, turn off script injection
        (for example bot or JavaScript detection) for this hostname at the edge. Do not relax the
        policy.
      </p>
    ) : null,
  );
}

export function transportsCard(now: number) {
  const read = ev("transports");
  const note =
    read === "current"
      ? null
      : pill("warn", L.evidenceNote(server.evidence().transports, Date.now()));
  const columns = [
    ["Project", "name"],
    ["Channel", ""],
    ["State", ""],
    ["Application message", ""],
    ["Push trigger", "optional-2"],
  ];
  const rows = [];
  if (server.evidence().transports.ok) {
    for (const project of L.transportProjects(server.transports() as TransportPayload | null)) {
      const name = projectName(project.projectId) || project.projectId;
      if (project.channels.length === 0) {
        rows.push(
          tableRow(columns, [
            name,
            "\u2014",
            status(
              "",
              project.contract === "health" ? L.healthLabel(project.sampleStatus) : "No history",
            ),
            project.contract === "health"
              ? "Transport health has not been sampled."
              : "No outbox row is stored for this project.",
            "\u2014",
          ]),
        );
      }
      for (const channel of project.channels) {
        rows.push(
          tableRow(columns, [
            name,
            transportName(channel.name),
            [
              status(
                read === "current" ? L.healthKind(channel.health) : "",
                L.healthLabel(channel.health),
              ),
              channel.reason ? <span className="sub">{L.healthReason(channel.reason)}</span> : null,
            ],
            channel.lastMessageAt
              ? ["Accepted by relay ", since(channel.lastMessageAt, now)]
              : channel.messageState
                ? L.stageLabel(channel.messageState)
                : channel.historicalState
                  ? L.outboxLabel(channel.historicalState)
                  : "No evidence",
            channel.lastPushAt
              ? ["Trigger accepted ", since(channel.lastPushAt, now)]
              : channel.pushState
                ? L.stageLabel(channel.pushState)
                : "No evidence",
          ]),
        );
      }
    }
  }
  return card(
    "Transports",
    [<span className="grow" />, note],
    <p className="card-note">
      What each channel last did. Historical relay acceptance is not current readiness, and neither
      is device delivery, which cannot be observed. Readiness per project is under Settings, Alerts.
    </p>,
    !server.evidence().transports.ok ? (
      <p className="empty">
        {read === "loading"
          ? "Reading transport evidence\u2026"
          : "Transport evidence could not be read. This does not mean no transport is configured."}
      </p>
    ) : rows.length === 0 ? (
      <p className="empty">No transport evidence is stored.</p>
    ) : (
      table(columns, rows)
    ),
  );
}

export function heartbeatsCard(overview: Overview, now: number) {
  const read = ev("diagnostics");
  const note =
    read === "current"
      ? null
      : pill("warn", L.evidenceNote(server.evidence().diagnostics, Date.now()));
  const configured = overview.monitors.filter(
    (monitor: Monitor) => monitor.kind === "signed_heartbeat",
  );
  const columns = [
    ["Monitor", "name"],
    ["Freshness", ""],
    ["Last heartbeat", "num"],
    ["Progress changed", "num optional-2"],
  ];
  let body;
  if (!server.evidence().diagnostics.ok) {
    body =
      read === "loading" ? (
        <p className="empty">Reading heartbeat evidence…</p>
      ) : configured.length === 0 ? (
        <p className="empty">
          Heartbeat evidence could not be read. No signed heartbeat monitor is in the monitor list.
        </p>
      ) : (
        table(
          columns,
          configured.map((monitor: Monitor) =>
            tableRow(columns, [
              monitor.name,
              status("warn", "Evidence unavailable", "The heartbeat diagnostics read failed"),
              "\u2014",
              "\u2014",
            ]),
          ),
        )
      );
  } else {
    const diagnostics = server.diagnostics();
    const listed = (Array.isArray(diagnostics?.monitors) ? diagnostics.monitors : []) as Monitor[];
    const hearts = listed.filter((monitor) => Boolean(monitor && monitor.heartbeat));
    body =
      hearts.length === 0 ? (
        <p className="empty">No signed heartbeat monitor is enabled.</p>
      ) : (
        table(
          columns,
          hearts.map((monitor: Monitor) => {
            const beat = monitor.heartbeat || {};
            const fresh = L.heartbeatState(beat, now);
            return tableRow(columns, [
              [
                monitorName(monitor.id),
                monitorName(monitor.id) === monitor.id ? null : (
                  <span className="sub mono">{monitor.id}</span>
                ),
              ],
              status(read === "current" ? fresh.kind : "", fresh.label),
              typeof beat.receivedAt === "number"
                ? since(beat.receivedAt, now)
                : "Not received yet",
              typeof beat.progressChangedAt === "number"
                ? since(beat.progressChangedAt, now)
                : "No progress recorded",
            ]);
          }),
        )
      );
  }
  return card("Heartbeats", [<span className="grow" />, note], body);
}

export function systemPanel(overview: Overview) {
  const now = overview.generatedAt;
  const held = ev("overview") === "current";
  const scheduler = overview.scheduler || {};
  const columns = [
    ["Signal", ""],
    ["State", ""],
    ["Evidence", ""],
  ];
  const line = (
    signal: string,
    kind: string,
    label: string,
    evidence: string | Array<string | ReturnType<typeof since>>,
  ) =>
    tableRow(columns, [signal, status(held ? kind : kind === "ok" ? "" : kind, label), evidence]);
  const drift = revisionDrift(scheduler);
  const rows = [
    line(
      "Scheduler",
      scheduler.state === "fresh" ? "ok" : scheduler.state === "stale" ? "bad" : "warn",
      scheduler.state === "fresh"
        ? "Fresh"
        : scheduler.state === "stale"
          ? "Stale"
          : scheduler.state === "uninitialized" || !scheduler.state
            ? "Not started"
            : scheduler.state,
      ["Last successful cycle ", since(scheduler.successAt, now)],
    ),
    line(
      "Monitoring",
      overview.monitoringEnabled ? "ok" : "warn",
      overview.monitoringEnabled ? "Enabled" : "Disabled",
      overview.monitoringEnabled ? "Checks are scheduled." : "Checks are not running.",
    ),
    line(
      "Alerting",
      overview.alertsEnabled ? "ok" : "warn",
      overview.alertsEnabled ? "Enabled" : "Paused",
      overview.alertsEnabled
        ? "Alerts are sent to the configured routes."
        : "Pages are not being sent.",
    ),
    line(
      "History",
      overview.recording ? "ok" : "warn",
      overview.recording ? "Recording" : "Off",
      overview.recording ? "Every check is stored." : "CHECK_HISTORY is false.",
    ),
    line(
      "Catalog",
      drift ? "warn" : typeof scheduler.catalogRevision === "number" ? "ok" : "",
      drift ? "Drift" : typeof scheduler.catalogRevision === "number" ? "In step" : "Unknown",
      (typeof scheduler.catalogRevision === "number"
        ? "Executing revision " + scheduler.catalogRevision
        : "No executed revision is reported") +
        (typeof scheduler.headRevision === "number"
          ? ", published revision " + scheduler.headRevision + "."
          : ", no published revision."),
    ),
  ];
  return [
    card(
      "Watchdog diagnostics",
      [
        <span className="grow" />,
        held ? null : pill("warn", L.evidenceNote(server.evidence().overview, Date.now())),
      ],
      table(columns, rows),
      <div className="card-foot">
        <span>Monitor data generated {stamp(now)}.</span>
        {scheduler.error ? (
          <span>
            Last scheduler error: <span className="mono">{scheduler.error}</span>
          </span>
        ) : null}
      </div>,
    ),
    state.operator ? transportsCard(now) : null,
    state.operator ? heartbeatsCard(overview, now) : null,
    cspCard(),
  ];
}
