import type { Monitor } from "./types";
import type { Overview } from "./types";
import type { Project } from "./types";
import * as L from "../model/model";
import { duration, countPhrase, ago, latency, explain, icon } from "../ui/core";
import { transportName } from "./notifications";
import {
  advisoryGap,
  card,
  deliveryModel,
  ev,
  incidentModel,
  kpi,
  pill,
  revisionDrift,
  runningOf,
  severityPill,
  status,
  textLink,
} from "./pieces";
import * as server from "../query/server";
import {
  STATUS,
  monitorById,
  monitorName,
  monitorsHash,
  navigate,
  projectName,
  state,
  update,
} from "./store";

/* ---------------------------------------------------------------- */
/* Overview                                                          */
/* ---------------------------------------------------------------- */

export function monitorRank(monitor: Monitor) {
  if (monitor.maintenance) return 5;
  if (monitor.status === "disabled" || monitor.enabled === false) return 6;
  if (monitor.status === "down") return 0;
  if (monitor.status === "degraded" || monitor.status === "misconfigured" || advisoryGap(monitor))
    return 1;
  if (monitor.stale) return 2;
  if (monitor.status === "unknown") return 3;
  return 4;
}

export function byRank(left: Monitor, right: Monitor) {
  return (
    monitorRank(left) - monitorRank(right) ||
    (left.name || left.id).localeCompare(right.name || right.id, undefined, {
      numeric: true,
      sensitivity: "base",
    })
  );
}

export function overviewMetrics(overview: Overview, monitors: Monitor[]) {
  const now = Date.now();
  const source = server.evidence().overview;
  const running = runningOf(monitors);
  const down = running.filter((monitor) => monitor.status === "down").length;
  const degraded = running.filter(
    (monitor) => monitor.status === "degraded" || monitor.status === "misconfigured",
  ).length;
  const paused = overview.monitors.filter(
    (monitor: Monitor) => !monitor.enabled || monitor.status === "disabled",
  ).length;
  const maintenance = overview.monitors.filter((monitor: Monitor) => monitor.maintenance).length;
  const covered = running.filter((monitor) => monitor.security).length;
  const gaps = running.filter(advisoryGap).length;
  const incidents = incidentModel();
  const open = state.operator
    ? L.countCell(server.evidence().incidents, incidents.counts.open, now, {
        nonzero: incidents.counts.critical ? "bad" : "warn",
      })
    : { known: false, value: "\u2014", kind: "", note: "Needs the operator token" };
  return (
    <div className="kpis" role="group" aria-label="Operational summary">
      {kpi(
        "Running",
        L.countCell(source, running.length, now, { zero: "warn", nonzero: "" }),
        "of " + overview.monitors.length + " configured",
        () => navigate("monitors"),
      )}
      {kpi(
        "Down",
        L.countCell(source, down, now),
        down ? "of " + running.length + " running" : "none down",
        () => navigate("monitors", "", "down"),
      )}
      {kpi(
        "Degraded",
        L.countCell(source, degraded, now, { nonzero: "warn" }),
        degraded ? "degraded or misconfigured" : "none",
        () => navigate("monitors", "", "degraded"),
      )}
      {kpi(
        "Open incidents",
        open,
        incidents.cut
          ? "at least, only the latest are loaded"
          : incidents.counts.open
            ? incidents.counts.critical +
              " critical \u00b7 " +
              incidents.counts.unacked +
              " unacknowledged"
            : "none open",
        () => navigate(state.operator ? "incidents" : "monitors"),
      )}
      {kpi(
        "Coverage gaps",
        L.countCell(source, gaps, now, { nonzero: "warn", zero: covered ? "ok" : "" }),
        covered
          ? "of " + countPhrase(covered, "covered service", "covered services")
          : "no vendor feed monitored",
        () => navigate("monitors", "", "security"),
      )}
      {kpi(
        "Paused / maintenance",
        L.countCell(source, paused + maintenance, now, { nonzero: "", zero: "" }),
        paused + " paused \u00b7 " + maintenance + " in maintenance",
        () => navigate("monitors", "", paused || !maintenance ? "paused" : "maintenance"),
      )}
    </div>
  );
}

/* Everything that needs the operator, most severe first. Each row carries
     the id of its monitor and project, so rows are told apart by identity
     and never by a display name. */
export function attentionQueue(overview: Overview, monitors: Monitor[]) {
  const items: ReturnType<typeof L.attentionItem>[] = [];
  const now = overview.generatedAt;
  const running = runningOf(monitors);
  const current = ev("overview") === "current";
  const add = (fields: Parameters<typeof L.attentionItem>[0]) =>
    items.push(L.attentionItem(fields));
  const monitorItem = (monitor: Monitor, fields: Parameters<typeof L.attentionItem>[0]) =>
    add(
      Object.assign(
        {
          title: monitor.name,
          monitorId: monitor.id,
          projectId: monitor.projectId,
          project: projectName(monitor.projectId),
          age: ago(monitor.lastCheckAt, now),
          action: () => navigate("monitors", monitor.id),
          sort: monitor.id,
        },
        fields,
      ),
    );
  if (state.operator && server.evidence().incidents.ok) {
    const held = ev("incidents") === "current" ? "" : " Last known, not current.";
    for (const incident of server.openIncidents()) {
      const monitor = monitorById(incident.monitorId);
      const critical = incident.severity === "critical";
      add({
        key: "incident:" + incident.id,
        bucket: critical ? "incident_critical" : "incident",
        kind: critical ? "bad" : "warn",
        title: monitorName(incident.monitorId),
        monitorId: incident.monitorId,
        projectId: (monitor && monitor.projectId) || incident.projectId || "",
        project: monitor
          ? projectName(monitor.projectId)
          : incident.projectId
            ? projectName(incident.projectId)
            : "",
        topic: "availability",
        source: "incident",
        detail:
          (incident.openReason || (incident.kind || "incident").replace(/_/g, " ")) +
          (monitor
            ? " Monitor is " + L.availabilityOf(monitor).label.toLowerCase() + " now."
            : "") +
          (typeof incident.ackedAt === "number" ? " Acknowledged." : " Unacknowledged.") +
          held,
        age:
          "open " +
          duration(typeof incident.openedAt === "number" ? now - incident.openedAt : undefined),
        action: () => navigate("incidents"),
        sort: incident.id,
      });
    }
  }
  for (const monitor of running) {
    if (monitor.status === "down") {
      monitorItem(monitor, {
        key: "down:" + monitor.id,
        bucket: "down",
        kind: "bad",
        topic: "availability",
        detail:
          "The last check failed" +
          (monitor.errorClass ? " (" + monitor.errorClass + ")" : "") +
          ". No incident is open for it.",
      });
    } else if (monitor.status === "unknown") {
      monitorItem(monitor, {
        key: "unknown:" + monitor.id,
        bucket: "stale",
        kind: "warn",
        topic: "availability",
        detail: "Status is unknown. Missing evidence is not a healthy result.",
      });
    } else if (monitor.stale) {
      monitorItem(monitor, {
        key: "stale:" + monitor.id,
        bucket: "stale",
        kind: "warn",
        topic: "availability",
        detail: "No recent check inside its window.",
      });
    } else if (monitor.status === "degraded" || monitor.status === "misconfigured") {
      monitorItem(monitor, {
        key: "degraded:" + monitor.id,
        bucket: "degraded",
        kind: "warn",
        topic: "availability",
        detail:
          ((monitor.status && STATUS[monitor.status]) || STATUS.unknown || ["", "Unknown"])[1] +
          (monitor.errorClass && monitor.errorClass !== monitor.status
            ? " (" + monitor.errorClass + ")"
            : "") +
          ".",
      });
    }
    const version = monitor.version;
    if (current && version?.updateAvailable === true) {
      monitorItem(monitor, {
        key: "update:" + monitor.id,
        bucket: "update",
        kind: "warn",
        topic: "update",
        detail: "Installed " + version.installed + " · Latest stable " + version.latest,
        age: "",
      });
    }
    if (advisoryGap(monitor)) {
      const coverage = L.coverageOf(monitor.security);
      if (!coverage) continue;
      monitorItem(monitor, {
        key: "security:" + monitor.id,
        bucket: "security",
        kind: "warn",
        topic: "security",
        detail:
          "Security coverage is " +
          coverage.label.toLowerCase() +
          ". This is separate from availability, which is " +
          L.availabilityOf(monitor).label.toLowerCase() +
          ".",
        age: monitor.security?.succeededAt
          ? "last success " + ago(monitor.security.succeededAt, now)
          : "no success yet",
        action: () => navigate("security"),
      });
    }
  }
  const system = (
    key: string,
    kind: string,
    title: string,
    detail: string,
    tab: string,
    bucket?: string,
  ) =>
    add({
      key,
      bucket: bucket || "impairment",
      kind,
      title,
      detail,
      action: () => navigate(tab),
    });
  const scheduler = overview.scheduler || {};
  if (ev("overview") !== "current") {
    system(
      "overview-stale",
      "warn",
      "Monitor evidence is not current",
      "The last successful observation is shown. This is not a current all-clear.",
      "system",
    );
  }
  if (overview.monitoringEnabled && scheduler.state === "stale") {
    system(
      "scheduler",
      "bad",
      "Watchdog scheduler is stale",
      "Last successful cycle " + ago(scheduler.successAt, now) + ".",
      "system",
    );
  }
  if (!overview.monitoringEnabled) {
    system(
      "monitoring",
      "warn",
      "Monitoring is disabled",
      "Checks are not running on this installation.",
      "system",
    );
  }
  if (!overview.alertsEnabled) {
    system(
      "alerts",
      "warn",
      "Alerting is paused",
      "Failures can still be recorded. Pages are not being sent.",
      "system",
    );
  }
  if (state.operator) {
    const incidents = incidentModel();
    if (incidents.state === "stale" || incidents.state === "unavailable") {
      system(
        "incidents-missing",
        "warn",
        incidents.state === "stale"
          ? "Incident evidence is stale"
          : "Incident evidence is unavailable",
        incidents.text,
        "incidents",
      );
    }
    const delivery = deliveryModel();
    if (!delivery.current && delivery.kind) {
      system(
        "delivery-missing",
        "warn",
        "Delivery evidence is not current",
        delivery.detail + ".",
        "notifications",
      );
    }
    if (server.evidence().failed.ok) {
      for (const alert of server.failed()) {
        const origin = L.deliveryOrigin(alert, overview.monitors, overview.projects);
        const monitor = monitorById(alert.monitorId);
        add({
          key: "failed:" + alert.id,
          bucket: "delivery",
          kind: "bad",
          title: origin.name || alert.monitorId || "Unknown monitor",
          monitorId: origin.monitorId || "",
          projectId: monitor ? monitor.projectId : "",
          project: origin.project || "",
          topic: "delivery",
          detail:
            origin.type +
            " was not delivered through " +
            transportName(alert.destination) +
            ": " +
            explain(
              typeof alert.lastError === "string" && alert.lastError
                ? alert.lastError
                : "terminal failure",
            ),
          age: alert.updatedAt ? ago(alert.updatedAt, now) : "",
          action: () => navigate("notifications", "", "problem"),
          sort: alert.id,
        });
      }
      const unlisted = L.reportedCount(server.failed().length, server.failedCounts().active);
      if (unlisted.truncated) {
        add({
          key: "failed-more",
          bucket: "delivery",
          kind: "bad",
          title: unlisted.total - unlisted.shown + " more delivery failures",
          topic: "delivery",
          detail:
            "The server lists the latest " +
            unlisted.shown +
            " of " +
            unlisted.total +
            " failures.",
          action: () => navigate("notifications", "", "problem"),
        });
      }
    }
  }
  return L.dedupeAttention(L.sortAttention(items));
}

export function exceptionsSection(overview: Overview, monitors: Monitor[]) {
  const items = attentionQueue(overview, monitors);
  if (items.length === 0) return null;
  const limit = state.attentionAll ? 50 : 8;
  const shown = items.slice(0, limit);
  const severe = items.filter((item) => item.kind === "bad").length;
  return card(
    "Needs attention",
    [
      <span className="count">{String(items.length)}</span>,
      <span className="grow" />,
      <span className="small muted">
        {severe
          ? severe + " severe \u00b7 " + (items.length - severe) + " warning"
          : "warnings only"}
      </span>,
    ],
    <div className="rows attention-list">
      {shown.map((item) => (
        <button
          key={"attention:" + item.key}
          type="button"
          className="row-link attention-row"
          data-key={"attention:" + item.key}
          onClick={item.action}
        >
          {pill(item.kind || "", L.attentionLabel(item))}
          <span className="title clip">{item.title}</span>
          <span className="meta">
            {(item.project ? item.project + " \u00b7 " : "") + item.detail}
          </span>
          <span className="age num">{item.age}</span>
          {icon("chevron", "chev")}
        </button>
      ))}
    </div>,
    items.length > 8 ? (
      <div className="card-foot">
        <span>
          {"Showing " +
            shown.length +
            " of " +
            items.length +
            ", most severe first." +
            (items.length > shown.length && state.attentionAll
              ? " Open Monitors and Incidents for the rest."
              : "")}
        </span>
        {textLink(
          state.attentionAll ? "Show fewer" : "Show " + Math.min(items.length, 50),
          () => {
            update((draft) => {
              draft.attentionAll = !draft.attentionAll;
            });
          },
          "attention-more",
        )}
      </div>
    ) : null,
  );
}

export function postureSection(overview: Overview, monitors: Monitor[], wide?: boolean) {
  const now = overview.generatedAt;
  const held = ev("overview") === "current";
  const lastKnown = "Last known " + ago(server.evidence().overview.observedAt, Date.now()) + ". ";
  const running = runningOf(monitors);
  const down = running.filter((monitor) => monitor.status === "down").length;
  const stale = running.filter((monitor) => monitor.stale).length;
  const unknown = running.filter((monitor) => monitor.status === "unknown").length;
  const unwell = running.filter(
    (monitor) =>
      monitor.status !== "healthy" && monitor.status !== "down" && monitor.status !== "unknown",
  ).length;
  const covered = running.filter((monitor) => monitor.security);
  const gaps = running.filter(advisoryGap).length;
  const scheduler = overview.scheduler || {};
  const cycle = "Last successful cycle " + ago(scheduler.successAt, now);
  const rows: Array<{ signal: string; kind: string; label: string; detail: string; tab: string }> =
    [];
  const row = (signal: string, kind: string, label: string, detail: string, tab: string) =>
    rows.push({ signal, kind, label, detail, tab });
  if (!overview.monitoringEnabled)
    row("Checks", "warn", "Off", "Monitoring is off. Nothing is being checked.", "system");
  else if (!held) row("Checks", "warn", "Last known", lastKnown + cycle + ".", "system");
  else if (scheduler.state === "fresh") row("Checks", "ok", "Running", cycle + ".", "system");
  else if (scheduler.state === "stale") row("Checks", "bad", "Stale", cycle + ".", "system");
  else row("Checks", "warn", "Not started", "The scheduler has not completed a cycle.", "system");
  const infra: [string, string, string] =
    running.length === 0
      ? ["warn", "Empty", "No enabled monitor is running."]
      : down > 0
        ? [
            "bad",
            "Down",
            countPhrase(down, "monitor", "monitors") + " down of " + running.length + " running.",
          ]
        : stale > 0
          ? [
              "warn",
              "Stale",
              countPhrase(stale, "monitor has", "monitors have") + " no recent check.",
            ]
          : unknown > 0
            ? [
                "warn",
                "Unknown",
                countPhrase(unknown, "monitor has", "monitors have") + " an unknown status.",
              ]
            : unwell > 0
              ? [
                  "warn",
                  "Degraded",
                  countPhrase(unwell, "monitor is", "monitors are") + " not healthy.",
                ]
              : [
                  "ok",
                  "Healthy",
                  countPhrase(running.length, "running monitor is", "running monitors are") +
                    " healthy.",
                ];
  row(
    "Infrastructure",
    held ? infra[0] : "warn",
    held ? infra[1] : "Last known",
    (held ? "" : lastKnown) + infra[2],
    "monitors",
  );
  if (state.operator) {
    const incidents = incidentModel();
    row(
      "Incidents",
      incidents.kind,
      incidents.state === "current"
        ? incidents.counts.open
          ? "Open"
          : "Clear"
        : incidents.state === "stale"
          ? "Last known"
          : incidents.state === "loading"
            ? "Loading"
            : "Unavailable",
      incidents.text,
      "incidents",
    );
  }
  row(
    "Alert routing",
    overview.alertsEnabled ? "ok" : "warn",
    overview.alertsEnabled ? "On" : "Paused",
    overview.alertsEnabled
      ? "Alerts are sent to the configured routes."
      : "Failures are recorded. Pages are not being sent.",
    state.operator ? "settings" : "system",
  );
  if (state.operator) {
    const delivery = deliveryModel();
    row("Delivery evidence", delivery.kind, delivery.label, delivery.detail + ".", "notifications");
  }
  if (covered.length === 0) {
    row("Security feeds", "", "None", "No vendor security monitor is configured.", "security");
  } else {
    const text = gaps
      ? gaps +
        " of " +
        countPhrase(covered.length, "service lacks", "services lack") +
        " current coverage."
      : countPhrase(covered.length, "service has", "services have") +
        " current advisory and release feeds.";
    row(
      "Security feeds",
      !held || gaps ? "warn" : "ok",
      !held ? "Last known" : gaps ? "Gaps" : "Current",
      (held ? "" : lastKnown) + text,
      "security",
    );
  }
  if (revisionDrift(scheduler)) {
    row(
      "Catalog",
      "warn",
      "Drift",
      "Executed revision " +
        scheduler.catalogRevision +
        " differs from published revision " +
        scheduler.headRevision +
        ".",
      "system",
    );
  }
  row(
    "History",
    overview.recording ? "ok" : "warn",
    overview.recording ? "Recording" : "Off",
    overview.recording ? "Every check is stored." : "Check history is off (CHECK_HISTORY=false).",
    "system",
  );
  return card(
    "Posture",
    null,
    <div className={"rows" + (wide ? " split" : "")}>
      {rows.map((item) => (
        <button
          key={"posture:" + item.signal}
          type="button"
          className="row-link posture-row"
          data-key={"posture:" + item.signal}
          onClick={() => {
            if (item.tab === "settings") location.hash = "settings/alerts";
            else navigate(state.operator || item.tab === "monitors" ? item.tab : "overview");
          }}
        >
          <span className="signal">{item.signal}</span>
          {status(item.kind, item.label)}
          <span className="evidence">{item.detail}</span>
        </button>
      ))}
    </div>,
  );
}

export function estateSection(overview: Overview) {
  const held = ev("overview") === "current";
  const large = overview.monitors.length > 24;
  const groups = overview.projects
    .map((project: Project) => ({
      project,
      rows: overview.monitors
        .filter((monitor: Monitor) => monitor.projectId === project.id)
        .sort(byRank),
    }))
    .filter((group) => group.rows.length > 0);
  const known: Record<string, boolean> = {};
  for (const project of overview.projects) known[project.id] = true;
  const orphans = overview.monitors
    .filter((monitor: Monitor) => !monitor.projectId || !known[monitor.projectId])
    .sort(byRank);
  if (orphans.length) groups.push({ project: { id: "", name: "No project" }, rows: orphans });
  return card(
    "Estate",
    [
      <span className="count">
        {countPhrase(overview.monitors.length, "monitor", "monitors") +
          " \u00b7 " +
          countPhrase(groups.length, "project", "projects")}
      </span>,
      <span className="grow" />,
      held ? null : pill("warn", L.evidenceNote(server.evidence().overview, Date.now())),
    ],
    <div className="estate">
      {groups.map(({ project, rows }) => {
        const shown = large ? rows.slice(0, 8) : rows;
        const trouble = rows.filter((monitor: Monitor) => monitorRank(monitor) < 4).length;
        return (
          <div className="estate-project">
            <header>
              <h3 className="clip">{project.name}</h3>
              <span className="small muted">
                {countPhrase(rows.length, "monitor", "monitors") +
                  (trouble ? " \u00b7 " + trouble + " need review" : "")}
              </span>
            </header>
            <div className="estate-head" aria-hidden="true">
              <span>Availability</span>
              <span>Monitor</span>
              <span>Security</span>
              <span className="right">Latency</span>
            </div>
            <div className="rows">
              {shown.map((monitor: Monitor) => {
                const availability = L.availabilityOf(monitor);
                const coverage = monitor.security ? L.coverageOf(monitor.security) : null;
                return (
                  <button
                    key={"estate:" + monitor.id}
                    type="button"
                    className="row-link estate-row"
                    data-key={"estate:" + monitor.id}
                    title={held ? undefined : "Last known, not current"}
                    onClick={() => navigate("monitors", monitor.id)}
                  >
                    {status(held ? availability.kind : "", availability.label)}
                    <span className="clip">{monitor.name}</span>
                    {coverage ? (
                      <span className="security">
                        {status(held ? coverage.kind : "", coverage.label)}
                      </span>
                    ) : (
                      <span className="security muted small">No feed</span>
                    )}
                    <span className="telemetry right">{latency(monitor.latencyMs)}</span>
                  </button>
                );
              })}
            </div>
            {shown.length < rows.length ? (
              <div className="estate-more">
                <a href={"#" + monitorsHash({ state: "all", project: project.id, q: "" })}>
                  {"All " + rows.length + " monitors in " + project.name}
                </a>
                <span className="muted">
                  {" \u00b7 showing the " + shown.length + " that most need review"}
                </span>
              </div>
            ) : null}
          </div>
        );
      })}
    </div>,
  );
}

export function recentContext() {
  if (!state.operator || !server.evidence().closed.ok) return null;
  const closed = server.closedIncidents().slice(0, 4);
  if (closed.length === 0) return null;
  const now = server.overview()?.generatedAt ?? Date.now();
  return card(
    "Recent recoveries",
    [
      <span className="grow" />,
      ev("closed") === "current"
        ? null
        : pill("warn", L.evidenceNote(server.evidence().closed, Date.now())),
      textLink("All incidents", () => navigate("incidents")),
    ],
    <div className="rows">
      {closed.map((incident) => {
        const monitor = monitorById(incident.monitorId);
        return (
          <button
            key={"recovery:" + incident.id}
            type="button"
            className="row-link recovery-row"
            data-key={"recovery:" + incident.id}
            onClick={() => navigate("incidents")}
          >
            {severityPill(incident)}
            <span className="clip">{monitorName(incident.monitorId)}</span>
            <span className="muted small">
              {(monitor ? projectName(monitor.projectId) + " \u00b7 " : "") +
                "resolved " +
                ago(incident.closedAt, now)}
            </span>
            <span className="num muted">
              {typeof incident.durationMs === "number"
                ? "lasted " + duration(incident.durationMs)
                : ""}
            </span>
          </button>
        );
      })}
    </div>,
  );
}
