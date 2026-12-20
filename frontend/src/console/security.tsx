import type { Monitor } from "./types";
import type { Overview } from "./types";
import * as L from "../model/model";
import { tableCells, table, icon } from "../ui/core";
import { availabilityStatus } from "./monitors";
import { card, ev, fact, kpi, pill, since, status, textLink } from "./pieces";
import { navigate, projectName, state, update } from "./store";
import * as server from "../query/server";

/* ---------------------------------------------------------------- */
/* Security                                                          */
/* ---------------------------------------------------------------- */

export function securityPanel(overview: Overview) {
  const now = overview.generatedAt;
  const held = ev("overview") === "current";
  const watched = overview.monitors.filter((monitor: Monitor) => monitor.security);
  const tally = { current: 0, incomplete: 0, stale: 0, unavailable: 0, unknown: 0 };
  for (const monitor of watched) {
    const coverage = L.coverageOf(monitor.security);
    const key = coverage?.key || "incomplete";
    if (
      key === "current" ||
      key === "incomplete" ||
      key === "stale" ||
      key === "unavailable" ||
      key === "unknown"
    ) {
      tally[key] += 1;
    } else {
      tally.incomplete += 1;
    }
  }
  const source = server.evidence().overview;
  const clock_ = Date.now();
  const cell = (count: number, tone: { nonzero?: string; zero?: string }) =>
    L.countCell(source, count, clock_, tone);
  const columns = [
    ["Service", "name"],
    ["Coverage", ""],
    ["Availability", "optional-2"],
    ["Advisory feed", ""],
    ["Release feed", ""],
    ["Last complete check", "num right optional"],
  ];
  const feed = (
    stateName: string | undefined,
    checkedAt: number | null | undefined,
    stale?: boolean,
  ) => [
    status(
      stale || (stateName !== "fresh" && stateName !== "cached") ? "warn" : held ? "ok" : "",
      L.feedStateLabel(stale ? "stale" : stateName),
    ),
    <span className="sub">checked {since(checkedAt, now)}</span>,
  ];
  const rank: Record<string, number> = {
    unavailable: 0,
    stale: 1,
    incomplete: 2,
    unknown: 3,
    current: 4,
  };
  const rows = [];
  const sorted = watched.slice().sort((left, right) => {
    const a = L.coverageOf(left.security)?.key || "incomplete";
    const b = L.coverageOf(right.security)?.key || "incomplete";
    return (
      (rank[a] ?? 2) - (rank[b] ?? 2) ||
      (left.name || left.id).localeCompare(right.name || right.id)
    );
  });
  for (const monitor of sorted) {
    const sec = monitor.security;
    const coverage = L.coverageOf(sec);
    if (!sec || !coverage) continue;
    const open = Boolean(state.expandedSecurity[monitor.id]);
    rows.push(
      <tr
        key={"security:" + monitor.id}
        className={open ? "open" : ""}
        data-key={"security:" + monitor.id}
      >
        {tableCells(columns, [
          [
            <button
              key={"security-toggle:" + monitor.id}
              className="disclosure"
              type="button"
              data-key={"security-toggle:" + monitor.id}
              aria-expanded={open ? "true" : "false"}
              onClick={() => {
                update((draft) => {
                  draft.expandedSecurity[monitor.id] = !open;
                });
              }}
            >
              {icon("chevron", "chev")}
              <span>{monitor.name}</span>
            </button>,
            <span className="sub">{projectName(monitor.projectId)}</span>,
          ],
          status(held ? coverage.kind : "", coverage.label),
          availabilityStatus(monitor),
          feed(sec.advisoriesState, sec.advisoriesCheckedAt, sec.advisoriesStale),
          feed(sec.releasesState, sec.releasesCheckedAt, sec.releasesStale),
          since(sec.succeededAt, now),
        ])}
      </tr>,
    );
    if (open) {
      rows.push(
        <tr
          key={"security-detail:" + monitor.id}
          className="detail"
          data-key={"security-detail:" + monitor.id}
        >
          <td colSpan={columns.length}>
            <div className="detail-panel">
              <dl className="facts span">
                {fact("What this means", coverage.detail)}
                {fact(
                  "Reported coverage",
                  <span className="mono">{sec.coverage || "unknown"}</span>,
                )}
                {fact("Feed error", <span className="mono">{sec.errorCode || "None"}</span>)}
                {fact(
                  "Known findings",
                  "Findings are sent as security alerts. This view shows coverage only.",
                )}
                {fact(
                  "Availability",
                  textLink("Open " + monitor.name + " in Monitors", () =>
                    navigate("monitors", monitor.id),
                  ),
                )}
              </dl>
            </div>
          </td>
        </tr>,
      );
    }
  }
  return [
    <div className="kpis compact" role="group" aria-label="Security coverage summary">
      {kpi(
        "Covered services",
        cell(watched.length, { nonzero: "", zero: "" }),
        "with a vendor feed",
      )}
      {kpi(
        "Current",
        cell(tally.current, { nonzero: "ok", zero: watched.length ? "warn" : "" }),
        "complete and fresh",
      )}
      {kpi("Incomplete", cell(tally.incomplete, { nonzero: "warn", zero: "" }), "partial coverage")}
      {kpi(
        "Stale or unavailable",
        cell(tally.stale + tally.unavailable, { nonzero: "warn", zero: "" }),
        tally.stale + " stale \u00b7 " + tally.unavailable + " unavailable",
      )}
      {kpi("Unknown", cell(tally.unknown, { nonzero: "warn", zero: "" }), "not established")}
      {kpi(
        "Known findings",
        { known: false, value: "\u2014", kind: "", note: "Not listed here" },
        "",
      )}
    </div>,
    card(
      "Vendor security coverage",
      [
        <span className="count">{String(watched.length)}</span>,
        <span className="grow" />,
        held ? null : pill("warn", L.evidenceNote(source, clock_)),
      ],
      <p className="card-note">
        Coverage says whether the vendor advisory and release feeds were read completely and
        recently. It is separate from availability: an incomplete feed is not a clean bill of
        health, and a feed outage does not mean the service is down. Findings arrive as security
        alerts and are not listed on this page.
      </p>,
      rows.length === 0 ? (
        <p className="empty">No vendor security monitor is configured.</p>
      ) : (
        table(columns, rows)
      ),
    ),
  ];
}
