import type { Incident } from "./types";
import * as L from "../model/model";
import { duration, countPhrase, clock, tableRow, table, icon, fieldValue } from "../ui/core";
import { transportName } from "./notifications";
import {
  banner,
  card,
  chips,
  contentWidth,
  ev,
  incidentModel,
  kpi,
  pill,
  severityPill,
  stamp,
  status,
  textLink,
} from "./pieces";
import * as server from "../query/server";
import {
  CLOSED_LIMIT,
  INCIDENT_COLUMNS,
  INCIDENT_QUICK_FILTERS,
  SEVERITY,
  SILENCE_CHOICES,
  act,
  monitorById,
  monitorName,
  navigate,
  projectName,
  state,
  update,
} from "./store";

/* ---------------------------------------------------------------- */
/* Incidents                                                         */
/* ---------------------------------------------------------------- */

export function incidentMatches(incident: Incident, now: number, filter = state.incidentFilter) {
  if (filter === "critical" && incident.severity !== "critical") return false;
  if (filter === "unacked" && typeof incident.ackedAt === "number") return false;
  if (
    filter === "silenced" &&
    !(typeof incident.silencedUntil === "number" && incident.silencedUntil > now)
  ) {
    return false;
  }
  return true;
}

export function incidentFilterChips(now: number) {
  return chips(
    "Filter incidents",
    "incident-chip:",
    INCIDENT_QUICK_FILTERS.map(([id, label]) => {
      const count = server
        .openIncidents()
        .filter((incident) => incidentMatches(incident, now, id)).length;
      return [id, label, count];
    }),
    state.incidentFilter,
    (id) => {
      update((draft) => {
        draft.incidentFilter = id;
      });
    },
  );
}

export function closedHistory() {
  return L.incidentHistory(
    server.evidence().closed,
    server.closedIncidents(),
    server.closedTruncated(),
    CLOSED_LIMIT,
  );
}

export function incidentsTabIntro(now: number) {
  const model = incidentModel();
  const clock_ = Date.now();
  const open = (count: number, tone?: { nonzero?: string; zero?: string }) =>
    L.countCell(server.evidence().incidents, count, clock_, tone);
  const history = closedHistory();
  const week = now - 7 * L.DAY;
  const resolved = server
    .closedIncidents()
    .filter(
      (incident) => typeof incident.closedAt === "number" && incident.closedAt >= week,
    ).length;
  const cut =
    history.truncated && typeof history.completeSince === "number" && history.completeSince > week;
  return [
    banner(model.kind, model.text),
    <div className="kpis compact" role="group" aria-label="Incident summary">
      {kpi(
        "Open",
        open(model.counts.open, { nonzero: model.counts.critical ? "bad" : "warn" }),
        model.cut ? "at least, latest loaded" : "incidents",
      )}
      {kpi("Critical", open(model.counts.critical), "of the open incidents")}
      {kpi("Unacknowledged", open(model.counts.unacked, { nonzero: "warn" }), "reminders continue")}
      {kpi("Silenced", open(model.counts.silenced, { nonzero: "", zero: "" }), "reminders paused")}
      {kpi(
        "Resolved, 7 days",
        L.countCell(server.evidence().closed, resolved, clock_, { nonzero: "", zero: "" }),
        cut ? "at least, older rows not loaded" : "closed in the last 7 days",
      )}
    </div>,
  ];
}

export function deliveryLines(incidentId: string) {
  const rows = server.deliveries().filter((row) => row.incidentId === incidentId);
  if (rows.length === 0) return null;
  return (
    <div className="row small">
      <span className="muted">Alerts:</span>
      {rows.map((row) =>
        status(
          L.deliveryKind(row.state),
          transportName(row.destination) + " \u00b7 " + L.outboxLabel(row.state),
        ),
      )}
      {textLink("Delivery evidence", () => navigate("notifications"))}
    </div>
  );
}

export function incidentView(incident: Incident, now: number) {
  const minutes = state.silence[incident.id] || SILENCE_CHOICES[0]?.[0] || 60;
  const live = monitorById(incident.monitorId);
  const acked = typeof incident.ackedAt === "number";
  const silenced = typeof incident.silencedUntil === "number" && incident.silencedUntil > now;
  const id = encodeURIComponent(incident.id);
  return (
    <div key={"incident:" + incident.id} className="incident" data-key={"incident:" + incident.id}>
      <div className="incident-body">
        <div className="incident-head">
          {severityPill(incident)}
          {textLink(monitorName(incident.monitorId), () =>
            navigate("monitors", incident.monitorId),
          )}
          {live ? <span className="muted small">{projectName(live.projectId)}</span> : null}
          <span className="muted small">
            {(incident.kind || "incident").replace(/_/g, " ") +
              " \u00b7 open " +
              duration(typeof incident.openedAt === "number" ? now - incident.openedAt : undefined)}
          </span>
        </div>
        <p className="wrap">{incident.openReason || incident.kind}</p>
        <div className="row small">
          {status(
            acked ? "ok" : "warn",
            acked ? "Acknowledged" : "Unacknowledged",
            acked ? clock(incident.ackedAt) : null,
          )}
          {silenced ? status("info", "Silenced until " + clock(incident.silencedUntil)) : null}
          {live
            ? status(
                L.availabilityOf(live).kind,
                "Monitor " + L.availabilityOf(live).label.toLowerCase() + " now",
                live.status === "healthy"
                  ? "The monitor has recovered. The incident stays open until it is closed."
                  : null,
              )
            : null}
        </div>
        <p className="small muted">
          Opened {stamp(incident.openedAt)}
          {incident.errorClass
            ? [" \u00b7 ", <span className="mono">{incident.errorClass}</span>]
            : null}
          {" \u00b7 " + countPhrase(incident.reminderCount || 0, "reminder sent", "reminders sent")}
          {live && live.status === "healthy"
            ? " \u00b7 The monitor has recovered. The incident stays open until it is closed."
            : ""}
        </p>
        {deliveryLines(incident.id)}
      </div>
      <div className="incident-actions">
        <button
          key={"ack:" + incident.id}
          type="button"
          data-key={"ack:" + incident.id}
          title={
            acked
              ? "Already acknowledged"
              : "Stops reminders. It does not close the incident or resume a monitor."
          }
          disabled={state.acting || acked}
          onClick={() =>
            act(
              "Acknowledge",
              "Incident acknowledged. Its reminders have stopped.",
              "/v1/incidents/" + id + "/ack",
            )
          }
        >
          {acked ? "Acknowledged" : "Acknowledge"}
        </button>
        <select
          key={"silence-for:" + incident.id}
          aria-label="Silence for"
          data-key={"silence-for:" + incident.id}
          onChange={(event) => {
            update((draft) => {
              draft.silence[incident.id] = Number(fieldValue(event));
            });
          }}
        >
          {SILENCE_CHOICES.map(([value, label]) => (
            <option value={value} selected={value === minutes}>
              {label}
            </option>
          ))}
        </select>
        <button
          key={"silence:" + incident.id}
          type="button"
          data-key={"silence:" + incident.id}
          title="Pauses reminders for the chosen time"
          disabled={state.acting}
          onClick={() =>
            act(
              "Silence",
              "Incident silenced. Its reminders are paused until then.",
              "/v1/incidents/" + id + "/silence",
              { minutes: state.silence[incident.id] || SILENCE_CHOICES[0]?.[0] || 60 },
            )
          }
        >
          Silence
        </button>
      </div>
    </div>
  );
}

export function openIncidentsCard(now: number) {
  const read = ev("incidents");
  const note =
    read === "current"
      ? null
      : pill("warn", L.evidenceNote(server.evidence().incidents, Date.now()));
  if (!server.evidence().incidents.ok) {
    return card(
      "Open incidents",
      [<span className="grow" />, note],
      <p className="empty">
        {read === "loading"
          ? "Reading open incidents\u2026"
          : "Open incidents could not be read. An empty list is not proof that nothing is open."}
      </p>,
    );
  }
  const total = server.openIncidents().length;
  if (total === 0) {
    return card(
      "Open incidents",
      [<span className="grow" />, note],
      read === "current" ? (
        <p className="empty ok">{icon("check", "glyph")}No incident is open.</p>
      ) : (
        <p className="empty">
          No incident was open at the last successful read. The latest read failed, so this is not a
          current all-clear.
        </p>
      ),
    );
  }
  const silent = (incident: Incident) =>
    typeof incident.silencedUntil === "number" && incident.silencedUntil > now;
  const filtered = server
    .openIncidents()
    .filter((incident) => incidentMatches(incident, now))
    .slice()
    .sort((left, right) => {
      const rank = (incident: Incident) =>
        (incident.severity === "critical" ? 0 : 2) + (typeof incident.ackedAt === "number" ? 1 : 0);
      return rank(left) - rank(right) || (left.openedAt || 0) - (right.openedAt || 0);
    });
  const bucket = (title: string, items: Incident[]) =>
    items.length === 0
      ? null
      : [
          <div className="group-label">{title + " \u00b7 " + items.length}</div>,
          items.map((incident: Incident) => incidentView(incident, now)),
        ];
  return card(
    "Open incidents",
    [
      <span className="count">
        {filtered.length === total ? String(total) : filtered.length + " of " + total}
      </span>,
      <span className="grow" />,
      note,
    ],
    <div className="toolbar">{incidentFilterChips(now)}</div>,
    filtered.length === 0 ? (
      <p className="empty">No open incident matches this filter.</p>
    ) : (
      <div className="incident-list">
        {bucket(
          "Needs action",
          filtered.filter((incident) => typeof incident.ackedAt !== "number" && !silent(incident)),
        )}
        {bucket(
          "Acknowledged",
          filtered.filter((incident) => typeof incident.ackedAt === "number" && !silent(incident)),
        )}
        {bucket("Silenced", filtered.filter(silent))}
      </div>
    ),
  );
}

export function timelineCard(now: number) {
  const incidents = (server.evidence().incidents.ok ? server.openIncidents() : []).concat(
    server.evidence().closed.ok ? server.closedIncidents() : [],
  );
  const range = state.timelineRange || L.preferredTimelineRange(incidents, now);
  const history = closedHistory();
  const monitors = server.overview()?.monitors || [];
  const model = L.timelineModel({
    incidents,
    range,
    now,
    completeSince: history.completeSince,
    extraLanes: state.timelineAll ? monitors.map((monitor) => monitor.id) : [],
    maxLanes: state.timelineAll ? 40 : 12,
  });
  const names: Record<string, number> = {};
  for (const lane of model.lanes) {
    const name = monitorName(lane.monitorId);
    names[name] = (names[name] || 0) + 1;
  }
  const laneName = (lane: { monitorId: string }) => {
    const name = monitorName(lane.monitorId);
    const monitor = monitorById(lane.monitorId);
    return (names[name] || 0) > 1 && monitor
      ? name + " \u00b7 " + projectName(monitor.projectId)
      : name;
  };
  const width = contentWidth() - 34;
  const label = width >= 640 ? Math.min(220, Math.round(width * 0.22)) : 0;
  const rowHeight = label ? 28 : 44;
  const axis = 22;
  const plot = width - label - 8;
  const height = model.lanes.length * rowHeight + axis;
  const px = (x: number) => label + x * plot;
  const fit = (text: string, room: number) => {
    const most = Math.max(8, Math.floor(room / 6.8));
    return text.length > most ? text.slice(0, most - 1) + "\u2026" : text;
  };
  const rangeWords = range === "24h" ? "24 hours" : range === "7d" ? "7 days" : "30 days";
  const marks = [];
  const hatch = "timeline-unknown";
  if (model.unknownUntil > 0 && model.lanes.length) {
    marks.push(
      <defs>
        <pattern
          id={hatch}
          width="6"
          height="6"
          patternUnits="userSpaceOnUse"
          patternTransform="rotate(-45)"
        >
          <rect width="2" height="6" className="hatch" />
        </pattern>
      </defs>,
      <rect
        className="unknown"
        x={String(label)}
        y="0"
        width={(model.unknownUntil * plot).toFixed(1)}
        height={String(height - axis)}
        fill={"url(#" + hatch + ")"}
      >
        <title>
          {"Resolved incidents before " +
            L.utcDay(typeof model.completeSince === "number" ? model.completeSince : 0) +
            " are not loaded"}
        </title>
      </rect>,
    );
  }
  const every = Math.ceil((model.ticks.length * 46) / Math.max(plot, 1));
  model.ticks.forEach((tick, index) => {
    marks.push(
      <line
        className="tick"
        x1={px(tick.x).toFixed(1)}
        x2={px(tick.x).toFixed(1)}
        y1="0"
        y2={String(height - axis + 4)}
      />,
    );
    if ((model.ticks.length - 1 - index) % every === 0) {
      marks.push(
        <text
          className="axis"
          x={px(tick.x).toFixed(1)}
          y={String(height - 5)}
          textAnchor={tick.x > 0.96 ? "end" : tick.x < 0.04 ? "start" : "middle"}
        >
          {tick.label}
        </text>,
      );
    }
  });
  model.lanes.forEach((lane, index) => {
    const top = index * rowHeight;
    const full = laneName(lane);
    const mid = label ? top + rowHeight / 2 : top + 31;
    marks.push(
      <text className="lane-name" x="0" y={String(label ? top + 18 : top + 14)}>
        {fit(full, label ? label - 12 : width)}
        <title>{full}</title>
      </text>,
      <line
        className="lane"
        x1="0"
        x2={String(width)}
        y1={String(top + rowHeight)}
        y2={String(top + rowHeight)}
      />,
    );
    /* An open incident is drawn over a resolved one that it overlaps. */
    const ordered = lane.marks
      .slice()
      .sort((left, right) => Number(left.open) - Number(right.open));
    for (const mark of ordered) {
      const kind = "mark " + (mark.open ? "open " : "closed ") + (mark.severity || "");
      const summary =
        (mark.count > 1
          ? mark.count + " brief incidents"
          : (mark.open ? "Open" : "Resolved") + " " + (mark.severity || "incident")) +
        " on " +
        full +
        ", " +
        (mark.clippedStart ? "began before this range, " : "") +
        (mark.count > 1
          ? "between " + clock(mark.openedAt) + " and " + clock(mark.end)
          : "from " +
            clock(mark.openedAt) +
            (mark.open ? ", still open after " : ", lasted ") +
            duration(mark.end - mark.openedAt));
      const x = px(mark.x0);
      let shape;
      if (mark.point && mark.count > 1) {
        shape = [
          <rect
            className={kind}
            x={(x - 9).toFixed(1)}
            y={String(mid - 7)}
            width="18"
            height="14"
            rx="7"
          />,
          <text className="mark-count" x={x.toFixed(1)} y={String(mid + 4)} textAnchor="middle">
            {String(mark.count)}
          </text>,
        ];
      } else if (mark.point) {
        shape = (
          <path className={kind} d={"M" + x.toFixed(1) + " " + (mid - 6) + "l6 6-6 6-6-6z"} />
        );
      } else {
        const start = mark.clippedStart
          ? (x + 5).toFixed(1) +
            " " +
            (mid - 6) +
            "L" +
            x.toFixed(1) +
            " " +
            mid +
            "L" +
            (x + 5).toFixed(1) +
            " " +
            (mid + 6)
          : x.toFixed(1) + " " + (mid - 6) + "V" + (mid + 6);
        shape = (
          <path
            className={kind}
            d={"M" + start + "H" + px(mark.x1).toFixed(1) + "V" + (mid - 6) + "z"}
          />
        );
      }
      marks.push(
        <g>
          <title>{summary}</title>
          {shape}
        </g>,
      );
    }
  });
  const listed = incidents
    .filter((incident) => {
      const end = typeof incident.closedAt === "number" ? incident.closedAt : now;
      return end >= model.start && (incident.openedAt || 0) <= now;
    })
    .sort((left, right) => (right.openedAt || 0) - (left.openedAt || 0));
  const listColumns = [
    ["Monitor", "name"],
    ["State", ""],
    ["Opened", "num"],
    ["Ended", "num"],
    ["Lasted", "num right"],
  ];
  const partial = [];
  if (!server.evidence().closed.ok)
    partial.push("Resolved incidents could not be read, so only open incidents are drawn.");
  else if (ev("closed") === "stale")
    partial.push(
      "Resolved incidents are " +
        L.evidenceNote(server.evidence().closed, Date.now()).toLowerCase() +
        ".",
    );
  if (!server.evidence().incidents.ok)
    partial.push("Open incidents could not be read and are not drawn.");
  if (model.unknownUntil > 0) {
    partial.push(
      "Only the latest " +
        history.loaded +
        " resolved incidents are loaded. The hatched span before " +
        L.utcDay(typeof model.completeSince === "number" ? model.completeSince : 0) +
        " is unknown, not incident-free.",
    );
  }
  return card(
    "Incident timeline",
    [
      <span className="count">{"last " + rangeWords + ", UTC"}</span>,
      <span className="grow" />,
      <label className="check small">
        <input
          key={"timeline-all"}
          type="checkbox"
          data-key="timeline-all"
          checked={state.timelineAll}
          onChange={(event) => {
            update((draft) => {
              draft.timelineAll = event.target.checked;
            });
          }}
        />
        Unaffected monitors
      </label>,
      chips(
        "Timeline range",
        "timeline:",
        [
          ["24h", "24 hours"],
          ["7d", "7 days"],
          ["30d", "30 days"],
        ],
        range,
        (id) => {
          update((draft) => {
            draft.timelineRange = id;
          });
        },
      ),
    ],
    partial.length ? <p className="card-note">{partial.join(" ")}</p> : null,
    model.lanes.length === 0 ? (
      <p className="empty">
        {"No loaded incident falls in the last " +
          rangeWords +
          ". Monitors without an incident are not drawn unless you ask for them."}
      </p>
    ) : (
      <div className="timeline">
        <svg
          viewBox={"0 0 " + width + " " + height}
          role="img"
          aria-label={
            model.incidents +
            " incidents on " +
            countPhrase(model.lanes.filter((lane) => !lane.extra).length, "monitor", "monitors") +
            " over the last " +
            rangeWords +
            ". The list below the chart gives each one."
          }
        >
          {marks}
        </svg>
        <div className="legend">
          <span className="key">
            <span className="swatch open" />
            Open, critical
          </span>
          <span className="key">
            <span className="swatch open warning" />
            Open, warning
          </span>
          <span className="key">
            <span className="swatch" />
            Resolved
          </span>
          <span className="key">
            <span className="swatch point" />
            Brief, marker not to scale
          </span>
          {model.unknownUntil > 0 ? (
            <span className="key">
              <span className="swatch unknown" />
              Not loaded
            </span>
          ) : null}
          {model.hiddenLanes > 0 ? (
            <span>{model.hiddenLanes + " more monitors are not drawn."}</span>
          ) : null}
        </div>
      </div>
    ),
    listed.length ? (
      <details key={"timeline-list"} className="settings-block" data-key="timeline-list">
        <summary>
          {"List " + countPhrase(listed.length, "incident", "incidents") + " in this range"}
        </summary>
        {table(
          listColumns,
          listed.slice(0, 50).map((incident) => {
            const open = typeof incident.closedAt !== "number";
            return tableRow(listColumns, [
              monitorName(incident.monitorId),
              status(
                open ? (incident.severity && SEVERITY[incident.severity]) || "warn" : "",
                open ? "Open" : "Resolved",
              ),
              stamp(incident.openedAt),
              open ? "\u2014" : stamp(incident.closedAt),
              duration(
                typeof incident.openedAt === "number"
                  ? (open ? now : incident.closedAt || now) - incident.openedAt
                  : undefined,
              ),
            ]);
          }),
        )}
        {listed.length > 50 ? (
          <p className="card-note">
            The first 50 are listed. Resolved incidents below has the rest.
          </p>
        ) : null}
      </details>
    ) : null,
  );
}

export function closedIncidentsCard() {
  const read = ev("closed");
  const history = closedHistory();
  const note =
    read === "current" ? null : pill("warn", L.evidenceNote(server.evidence().closed, Date.now()));
  if (server.closedIncidents().length === 0) {
    return card(
      "Resolved incidents",
      [<span className="grow" />, note],
      <p className="empty">
        {!server.evidence().closed.ok
          ? read === "loading"
            ? "Reading resolved incidents\u2026"
            : "Resolved incidents could not be read. This is not an empty history."
          : read === "current"
            ? "No resolved incident is stored in the recorded history."
            : "No resolved incident was stored at the last successful read."}
      </p>,
    );
  }
  const shown = server.closedIncidents().slice(0, state.closedShown);
  return card(
    "Resolved incidents",
    [
      <span className="count">
        {history.truncated ? "latest " + history.loaded : String(history.loaded)}
      </span>,
      <span className="grow" />,
      note,
    ],
    table(
      INCIDENT_COLUMNS,
      shown.map((incident) =>
        tableRow(INCIDENT_COLUMNS, [
          textLink(monitorName(incident.monitorId), () => navigate("monitors", incident.monitorId)),
          severityPill(incident),
          stamp(incident.openedAt),
          stamp(incident.closedAt),
          typeof incident.durationMs === "number" ? duration(incident.durationMs) : "\u2014",
          (incident.closeReason || "").replace(/_/g, " ") || "\u2014",
        ]),
      ),
    ),
    <div className="card-foot">
      <span>
        {"Showing " +
          shown.length +
          " of " +
          history.loaded +
          " loaded." +
          (history.truncated ? " " + history.note : "")}
      </span>
      {shown.length < server.closedIncidents().length
        ? textLink(
            "Show 20 more",
            () => {
              update((draft) => {
                draft.closedShown += 20;
              });
            },
            "closed-more",
          )
        : null}
    </div>,
  );
}
