import type { Monitor } from "./types";
import type { Overview } from "./types";
import type { Project } from "./types";
import * as L from "../model/model";
import {
  percent,
  duration,
  countPhrase,
  clock,
  latency,
  kindLabel,
  scrub,
  utcTime,
  bars,
  tableCells,
  tableRow,
  table,
  icon,
  fieldValue,
} from "../ui/core";
import { DeferredBars } from "../ui/deferred-bars";
import { byRank, monitorRank } from "./overview";
import { advisoryGap, card, chips, ev, fact, pill, since, stamp, status, textLink } from "./pieces";
import * as server from "../query/server";
import {
  CHECK_COLUMNS,
  MAINTENANCE_CHOICES,
  MONITOR_COLUMNS,
  MONITOR_QUICK_FILTERS,
  STATUS,
  act,
  askConfirm,
  loadDetail,
  monitorsHash,
  projectName,
  state,
  toggle,
  update,
} from "./store";

/* ---------------------------------------------------------------- */
/* Monitors                                                          */
/* ---------------------------------------------------------------- */

export function axisText(x: number, y: number, text: string, anchor?: string) {
  return (
    <text
      x={String(x)}
      y={String(y)}
      className="axis"
      textAnchor={anchor === "end" || anchor === "middle" ? anchor : "start"}
    >
      {text}
    </text>
  );
}

/* Individual check latency over the time the checks ran. The vertical
     axis starts at zero and names its unit. A check without a latency is a
     marked gap. Nothing is averaged. */
export function latencyChart(
  checks: Array<{ at?: number; latencyMs?: number | null; status?: string }> | undefined,
) {
  const model = L.latencyModel(checks);
  if (!model) return null;
  const width = 560;
  const height = 148;
  const left = 64;
  const right = 10;
  const top = 10;
  const bottom = 24;
  const plotW = width - left - right;
  const plotH = height - top - bottom;
  const px = (x: number) => left + x * plotW;
  const py = (y: number) => top + (1 - y) * plotH;
  const points = model.segments.flat();
  const all = points
    .map((point) => ({ x: point.x, text: utcTime(point.at) + " \u00b7 " + point.ms + " ms" }))
    .concat(
      model.missing.map((gap) => ({
        x: gap.x,
        text: utcTime(gap.at) + " \u00b7 no latency (" + gap.status + ")",
      })),
    )
    .sort((a, b) => a.x - b.x);
  const rest =
    model.samples +
    " checks \u00b7 " +
    model.low +
    "\u2013" +
    model.peak +
    " ms" +
    (model.missing.length ? " \u00b7 " + model.missing.length + " without a latency" : "");
  const handlers = scrub(all.length, (index) => all[index]?.text || rest, rest);
  const svg = (
    <svg
      className="chart latency-chart"
      viewBox={"0 0 " + width + " " + height}
      role="img"
      aria-label={
        "Latency of " +
        model.samples +
        " individual checks from " +
        utcTime(model.first) +
        " to " +
        utcTime(model.last) +
        ", between " +
        model.low +
        " and " +
        model.peak +
        " milliseconds. " +
        (model.missing.length
          ? model.missing.length + " checks returned no latency and are marked as gaps. "
          : "") +
        "Use the arrow keys to read each check. The recent checks table lists the same values."
      }
      {...handlers}
      ref={(node) => {
        if (!node) return;
        const chart = node as SVGSVGElement & {
          __pick?: (ratio: number) => number;
          __x?: (at: number) => number;
        };
        chart.__pick = (ratio) => {
          const x = (ratio * width - left) / plotW;
          let best = 0;
          for (let index = 1; index < all.length; index += 1) {
            const current = all[index];
            const chosen = all[best];
            if (current && chosen && Math.abs(current.x - x) < Math.abs(chosen.x - x)) best = index;
          }
          return best;
        };
        chart.__x = (index: number) => px(all[index]?.x || 0);
      }}
    >
      {model.yTicks.map((tick) => (
        <line
          className="grid"
          x1={String(left)}
          x2={String(width - right)}
          y1={String(py(tick / model.top))}
          y2={String(py(tick / model.top))}
        />
      ))}
      {model.yTicks.map((tick) =>
        axisText(
          left - 6,
          py(tick / model.top) + 4,
          tick + (tick === model.top ? " ms" : ""),
          "end",
        ),
      )}
      {axisText(left, height - 6, utcTime(model.first))}
      {axisText(width - right, height - 6, utcTime(model.last), "end")}
      <line className="chart-cursor" x1="-10" x2="-10" y1={String(top)} y2={String(top + plotH)} />
      {model.segments.map((segment) => (
        <polyline
          className="series"
          points={segment
            .map((point) => px(point.x).toFixed(1) + "," + py(point.y).toFixed(1))
            .join(" ")}
        />
      ))}
      {points.map((point) => (
        <circle className="dot" cx={px(point.x).toFixed(1)} cy={py(point.y).toFixed(1)} r="2" />
      ))}
      {model.missing.map((gap) => (
        <path
          className="gap"
          d={"M" + (px(gap.x) - 3).toFixed(1) + " " + (top + plotH - 7) + "l6 6m0-6l-6 6"}
        />
      ))}
    </svg>
  );
  return (
    <div className="chart-box">
      {svg}
      <p className="chart-readout">{rest}</p>
    </div>
  );
}

export function monitorMatchesKind(monitor: Monitor, kind: string) {
  if (kind === "down") return monitor.status === "down";
  if (kind === "stale") return Boolean(monitor.stale);
  if (kind === "maintenance") return Boolean(monitor.maintenance);
  if (kind === "degraded") {
    return monitor.status === "degraded" || monitor.status === "misconfigured";
  }
  if (kind === "security") return advisoryGap(monitor);
  if (kind === "paused") return monitor.enabled === false || monitor.status === "disabled";
  if (kind === "healthy") {
    return (
      monitor.status === "healthy" &&
      !monitor.stale &&
      !monitor.maintenance &&
      !advisoryGap(monitor)
    );
  }
  return true;
}

export function monitorMatchesText(monitor: Monitor) {
  if (state.monitorProject && monitor.projectId !== state.monitorProject) return false;
  const q = state.monitorFilter.trim().toLowerCase();
  if (!q) return true;
  return (
    (monitor.name || "").toLowerCase().includes(q) ||
    monitor.id.toLowerCase().includes(q) ||
    (monitor.kind || "").toLowerCase().includes(q) ||
    projectName(monitor.projectId).toLowerCase().includes(q)
  );
}

export function monitorMatches(monitor: Monitor) {
  return monitorMatchesKind(monitor, state.monitorFilterKind) && monitorMatchesText(monitor);
}

/* The tone of a monitor state is kept only while the overview is current. */
export function availabilityStatus(monitor: Monitor) {
  const availability = L.availabilityOf(monitor);
  const held = ev("overview") === "current";
  return status(
    held ? availability.kind : "",
    availability.label,
    held ? null : "Last known, not current",
  );
}

export function coverageStatus(monitor: Monitor) {
  if (!monitor.security)
    return (
      <span className="muted" title="No vendor feed is monitored">
        —
      </span>
    );
  const coverage = L.coverageOf(monitor.security);
  const held = ev("overview") === "current";
  if (!coverage) return status("", "Unknown");
  return status(
    held ? coverage.kind : "",
    coverage.label,
    held ? coverage.detail : "Last known, not current",
  );
}

function updateStatus(version: NonNullable<Monitor["version"]>) {
  if (ev("overview") !== "current")
    return status("", "Update status unknown", "Dashboard data is stale");
  if (version.updateAvailable === true) return status("warn", "Update available");
  if (version.updateAvailable === false) return status("ok", "Up to date");
  return status("", version.releaseStale ? "Release data is stale" : "Update status unknown");
}

export function recordedPercent(ratio: unknown, days: unknown) {
  const coverage = L.uptimeCoverage(days);
  if (!coverage.partial) return percent(ratio);
  return [
    percent(ratio),
    <span className="sub" title={L.uptimeCaption(coverage)}>
      {coverage.recorded === 0 ? "no history" : "of " + coverage.recorded + " d"}
    </span>,
  ];
}

/* The windows of one monitor, and the control that starts one. */
export function maintenanceView(monitor: Monitor) {
  const id = encodeURIComponent(monitor.id);
  const windows = (server.overview()?.maintenanceWindows || []).filter(
    (item) => item.monitorId === monitor.id,
  );
  const lines = windows.map((item) => (
    <div className="row">
      <span className="grow">
        {item.active ? "In maintenance until " : "Maintenance planned from "}
        {item.active ? null : [stamp(item.startsAt), " until "]}
        {stamp(item.endsAt)}
        {item.note ? ". " + item.note : ""}. The monitor is not checked during a window.
      </span>
      {state.operator ? (
        <button
          key={"maintenance-end:" + item.id}
          type="button"
          data-key={"maintenance-end:" + item.id}
          disabled={state.acting}
          onClick={() =>
            askConfirm(
              item.active ? "End maintenance" : "Cancel maintenance",
              item.active
                ? "Checks for this monitor resume on the next cycle."
                : "The planned window is removed.",
              item.active ? "End now" : "Cancel window",
              () =>
                act(
                  "Ending the window",
                  item.active
                    ? "Maintenance ended. The monitor is checked again from the next cycle."
                    : "Planned maintenance cancelled.",
                  "/v1/maintenance/" + encodeURIComponent(item.id || "") + "/end",
                ),
            )
          }
        >
          {item.active ? "End now" : "Cancel"}
        </button>
      ) : null}
    </div>
  ));
  if (!state.operator && lines.length === 0) return null;
  const minutes = state.maintenance[monitor.id] || MAINTENANCE_CHOICES[1]?.[0] || 60;
  return (
    <div className="maintenance span">
      <h3>Maintenance</h3>
      {lines}
      {state.operator ? (
        <div className="row">
          <label className="field">
            Duration
            <select
              key={"maintenance-for:" + monitor.id}
              data-key={"maintenance-for:" + monitor.id}
              onChange={(event) => {
                update((draft) => {
                  draft.maintenance[monitor.id] = Number(fieldValue(event));
                });
              }}
            >
              {MAINTENANCE_CHOICES.map(([value, label]) => (
                <option value={value} selected={value === minutes}>
                  {label}
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            Note (optional)
            <input
              key={"maintenance-note:" + monitor.id}
              type="text"
              data-key={"maintenance-note:" + monitor.id}
              value={state.maintenanceNote[monitor.id] || ""}
              maxLength={200}
              onInput={(event) => {
                if (event.currentTarget instanceof HTMLInputElement) {
                  const value = event.currentTarget.value;
                  update((draft) => {
                    draft.maintenanceNote[monitor.id] = value;
                  });
                }
              }}
            />
          </label>
          <button
            key={"maintenance-start:" + monitor.id}
            type="button"
            data-key={"maintenance-start:" + monitor.id}
            disabled={state.acting}
            title="The monitor is not checked until the window ends"
            onClick={() => {
              const body: { minutes: number; note?: string } = {
                minutes: state.maintenance[monitor.id] || MAINTENANCE_CHOICES[1]?.[0] || 60,
              };
              const written = (state.maintenanceNote[monitor.id] || "").trim();
              if (written) body.note = written;
              act(
                "Starting maintenance",
                "Maintenance started. The monitor is not checked until it ends.",
                "/v1/monitors/" + id + "/maintenance",
                body,
              );
            }}
          >
            Start maintenance
          </button>
        </div>
      ) : null}
    </div>
  );
}

export function historyView(monitor: Monitor, now: number) {
  const id = monitor.id;
  const detail = server.detail(id);
  if (detail.loading)
    return (
      <p className="muted span" role="status">
        Loading history…
      </p>
    );
  if (detail.error) {
    return (
      <p className="muted span">
        {detail.error + " "}
        {textLink("Try again", () => {
          loadDetail(id);
        })}
      </p>
    );
  }
  const windowsHeld = detail.windows || {};
  const checksHeld = detail.checks || [];
  const windowColumns = [
    ["Window", ""],
    ["Uptime", "num right"],
    ["Checks", "num right"],
    ["Down", "num right"],
    ["Avg latency", "num right"],
    ["History behind it", ""],
  ];
  const windows = ["24h", "7d", "30d", "90d"].map((name) => {
    const row = L.windowSummary(name, windowsHeld[name], detail.days, now);
    return tableRow(windowColumns, [
      "Last " + name,
      percent(row.uptime),
      String(row.checks),
      String(row.down),
      latency(row.averageLatencyMs),
      row.partial || row.checks === 0 ? (
        status("warn", row.coverage, "Uptime covers only the recorded part of this window")
      ) : (
        <span className="muted">{row.coverage || "Checks recorded"}</span>
      ),
    ]);
  });
  const series = L.dailySeries(detail.days, now, 90);
  const checks = checksHeld.map((check) => {
    const pair = (check.status && STATUS[check.status]) || STATUS.unknown || ["", "Unknown"];
    const [kind, label] = pair;
    return tableRow(CHECK_COLUMNS, [
      stamp(check.at),
      status(kind, label),
      latency(check.latencyMs),
      check.errorClass || "\u2014",
    ]);
  });
  return [
    <div className="span">
      <h3>Uptime by window</h3>
      {table(windowColumns, windows)}
    </div>,
    <div className="span">
      <h3>{"Latency of the " + checksHeld.length + " most recent checks (ms, UTC)"}</h3>
      {latencyChart(checksHeld) || (
        <p className="muted small">
          Fewer than two checks have a latency, so there is nothing to chart.
        </p>
      )}
    </div>,
    <div className="span">
      <h3>Daily uptime, last 90 days (UTC)</h3>
      {bars(series.firstDay, series.days, true)}
    </div>,
    <div className="span">
      <h3>Recent checks</h3>
      {checksHeld.length === 0 ? (
        <p className="muted small">No checks are recorded for this monitor.</p>
      ) : (
        table(CHECK_COLUMNS, checks)
      )}
      <div className="row small muted card-foot">
        <span>
          {detail.stale
            ? "The latest history read failed. Showing the read from "
            : "History read "}
          {since(detail.loadedAt, Date.now())}.
        </span>
        {detail.nextBefore
          ? textLink(
              "Load earlier checks",
              () => loadDetail(id, detail.nextBefore ?? undefined),
              "more:" + id,
            )
          : null}
      </div>
    </div>,
  ];
}

export function detailView(monitor: Monitor, now: number) {
  const coverage = monitor.security ? L.coverageOf(monitor.security) : null;
  const version = monitor.version;
  return (
    <div className="detail-panel">
      <dl className="facts span">
        {fact("Availability", availabilityStatus(monitor))}
        {fact("Last check", since(monitor.lastCheckAt, now))}
        {fact("Last success", since(monitor.lastSuccessAt, now))}
        {fact(
          "Failures in a row",
          <span className="num">{String(monitor.consecutiveFailures || 0)}</span>,
        )}
        {fact("Last error", <span className="mono">{monitor.errorClass || "None"}</span>)}
        {fact(
          "Security coverage",
          coverage ? (
            [coverageStatus(monitor), <div className="small muted">{coverage.detail}</div>]
          ) : (
            <span className="muted">No vendor feed is monitored</span>
          ),
        )}
        {version ? (
          <>
            {fact("Installed version", version.installed ?? "Unknown")}
            {fact(
              version.latest && (version.releaseStale || ev("overview") !== "current")
                ? "Last known stable release"
                : "Latest stable release",
              version.releaseUrl ? (
                <a href={version.releaseUrl} target="_blank" rel="noreferrer">
                  {version.latest}
                </a>
              ) : (
                (version.latest ?? "Unknown")
              ),
            )}
            {fact("Update status", updateStatus(version))}
          </>
        ) : null}
        {fact(
          "Check",
          kindLabel(monitor.kind) + " every " + duration((monitor.intervalSeconds || 60) * 1000),
        )}
        {fact("Identity", [
          <span className="mono">{monitor.id}</span>,
          <div className="small muted">
            {(monitor.severity || "critical") +
              " severity" +
              (monitor.public ? " \u00b7 on the public status page" : "")}
          </div>,
        ])}
      </dl>
      {historyView(monitor, now)}
      {maintenanceView(monitor)}
    </div>
  );
}

export function monitorRows(monitor: Monitor, now: number) {
  const daily = server.daily(monitor.id);
  const uptime = daily.uptime || {};
  const open = Boolean(state.expanded[monitor.id]);
  const trouble = monitor.errorClass && monitor.status !== "healthy" ? monitor.errorClass : "";
  const version = monitor.version;
  const rows = [
    <tr key={"row:" + monitor.id} className={open ? "open" : ""} data-key={"row:" + monitor.id}>
      {tableCells(MONITOR_COLUMNS, [
        [
          <button
            key={"toggle:" + monitor.id}
            className="disclosure"
            type="button"
            data-key={"toggle:" + monitor.id}
            aria-expanded={open ? "true" : "false"}
            onClick={() => toggle(monitor.id)}
          >
            {icon("chevron", "chev")}
            <span className="monitor-name">{monitor.name}</span>
          </button>,
          <span className="sub">
            {kindLabel(monitor.kind) +
              (monitor.public ? " \u00b7 public" : "") +
              (monitor.maintenance
                ? " \u00b7 maintenance until " + clock(monitor.maintenance.endsAt)
                : "")}
          </span>,
          version ? (
            <span className="sub">
              {version.installed ? "Installed " + version.installed : "Installed version unknown"}
              {" · "}
              {updateStatus(version)}
            </span>
          ) : null,
          trouble ? <span className="sub bad mono">{trouble}</span> : null,
        ],
        availabilityStatus(monitor),
        coverageStatus(monitor),
        since(monitor.lastCheckAt, now),
        latency(monitor.latencyMs),
        <DeferredBars firstDay={server.firstDay()} daily={daily.days} />,
        recordedPercent(uptime["30d"], daily.days),
        recordedPercent(uptime["90d"], daily.days),
      ])}
    </tr>,
  ];
  if (open) {
    rows.push(
      <tr key={"detail:" + monitor.id} className="detail" data-key={"detail:" + monitor.id}>
        <td colSpan={MONITOR_COLUMNS.length}>{detailView(monitor, now)}</td>
      </tr>,
    );
  }
  return rows;
}

export function monitorFilterBar(overview: Overview, shown: number) {
  const inText = overview.monitors.filter(monitorMatchesText);
  const filtered = state.monitorFilterKind !== "all" || state.monitorFilter || state.monitorProject;
  return (
    <div className="toolbar">
      <input
        key={"monitor-filter"}
        type="search"
        data-key="monitor-filter"
        aria-label="Search monitors"
        value={state.monitorFilter}
        placeholder="Search name, id, type or project"
        onInput={(event) => {
          if (event.currentTarget instanceof HTMLInputElement) {
            const value = event.currentTarget.value;
            update((draft) => {
              draft.monitorFilter = value;
            });
          }
          /* Typing rewrites the address in place. It does not add history. */
          globalThis.history.replaceState(null, "", "#" + monitorsHash());
        }}
      />
      {overview.projects.length > 1 ? (
        <select
          key={"monitor-project"}
          data-key="monitor-project"
          aria-label="Project"
          onChange={(event) => {
            location.hash = monitorsHash({ project: fieldValue(event) });
          }}
        >
          {[
            <option value="" selected={!state.monitorProject}>
              All projects
            </option>,
          ].concat(
            overview.projects.map((project: Project) => (
              <option value={project.id} selected={project.id === state.monitorProject}>
                {project.name}
              </option>
            )),
          )}
        </select>
      ) : null}
      {chips(
        "Filter monitors by state",
        "chip:",
        MONITOR_QUICK_FILTERS.map(([id, label]) => [
          id,
          label,
          inText.filter((monitor: Monitor) => monitorMatchesKind(monitor, id)).length,
        ]),
        state.monitorFilterKind,
        (id) => {
          location.hash = monitorsHash({ state: id });
        },
      )}
      <span className="grow" />
      <span className="small muted" role="status">
        {filtered
          ? shown + " of " + overview.monitors.length + " monitors"
          : overview.monitors.length + " monitors"}
      </span>
      {filtered
        ? textLink(
            "Clear filters",
            () => {
              location.hash = "monitors";
            },
            "clear-filters",
          )
        : null}
    </div>
  );
}

export function monitorsCard(overview: Overview) {
  const rows = [];
  let shown = 0;
  const now = overview.generatedAt;
  const known: Record<string, boolean> = {};
  for (const project of overview.projects) known[project.id] = true;
  const groups: Array<{ id: string | null; name: string }> = overview.projects.map((project) => ({
    id: project.id,
    name: project.name || project.id,
  }));
  if (
    overview.monitors.some((monitor: Monitor) => !monitor.projectId || !known[monitor.projectId])
  ) {
    groups.push({ id: null, name: "No project" });
  }
  for (const project of groups) {
    const monitors = overview.monitors
      .filter(
        (monitor: Monitor) =>
          (project.id === null
            ? !monitor.projectId || !known[monitor.projectId]
            : monitor.projectId === project.id) && monitorMatches(monitor),
      )
      .sort(byRank);
    if (monitors.length === 0) continue;
    shown += monitors.length;
    const trouble = monitors.filter((monitor: Monitor) => monitorRank(monitor) < 4).length;
    rows.push(
      <tr key={"group:" + project.id} className="group" data-key={"group:" + project.id}>
        <td colSpan={MONITOR_COLUMNS.length}>
          {project.name}
          <span className="count">
            {countPhrase(monitors.length, "monitor", "monitors") +
              (trouble ? " \u00b7 " + trouble + " need review" : "")}
          </span>
        </td>
      </tr>,
    );
    for (const monitor of monitors) rows.push(...monitorRows(monitor, now));
  }
  return card(
    "Monitors",
    [
      <span className="grow" />,
      ev("overview") === "current"
        ? null
        : pill("warn", L.evidenceNote(server.evidence().overview, Date.now())),
      ev("daily") === "current" || ev("daily") === "loading"
        ? null
        : pill(
            "warn",
            "Uptime " + L.evidenceNote(server.evidence().daily, Date.now()).toLowerCase(),
          ),
      overview.recording ? null : pill("warn", "Check history is off", "CHECK_HISTORY=false"),
    ],
    monitorFilterBar(overview, shown),
    rows.length === 0 ? (
      <p className="empty">
        {overview.monitors.length === 0
          ? "No monitor is configured yet. "
          : "No monitor matches these filters. "}
        {overview.monitors.length === 0 ? (
          <a href="/setup">Set up a project</a>
        ) : (
          textLink("Clear filters", () => {
            location.hash = "monitors";
          })
        )}
      </p>
    ) : (
      table(MONITOR_COLUMNS, rows)
    ),
  );
}
