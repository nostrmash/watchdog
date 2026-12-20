import type { Monitor } from "./types";
import type { Overview } from "./types";
import { explainNode, notice, brand, icon } from "../ui/core";
import {
  closedIncidentsCard,
  incidentsTabIntro,
  openIncidentsCard,
  timelineCard,
} from "./incidents";
import { monitorsCard } from "./monitors";
import { deliveryCard, deliveryRows, deliverySummary, testCard } from "./notifications";
import {
  estateSection,
  exceptionsSection,
  overviewMetrics,
  postureSection,
  recentContext,
} from "./overview";
import {
  card,
  ev,
  evidenceNotice,
  MobileNav,
  navBar,
  operatorBanner,
  operatorHealth,
  since,
  status,
  ThemeButton,
} from "./pieces";
import { securityPanel } from "./security";
import { settingsPanel } from "./settings";
import { ConfirmDialog } from "./ConfirmDialog";
import {
  DASHBOARD_TABS,
  api,
  bootFailed,
  navigate,
  refresh,
  signOut,
  state,
  update,
} from "./store";
import { captureSessionOp, sessionOpCurrent } from "./session-op";
import { useOperator } from "./operator";
import { systemPanel } from "./system";
import * as server from "../query/server";

/* ---------------------------------------------------------------- */
/* Shell                                                             */
/* ---------------------------------------------------------------- */

export async function undoDismissed() {
  if (state.acting || !state.undoIds.length) return;
  const op = captureSessionOp();
  const ids = state.undoIds.slice();
  update((draft) => {
    draft.acting = true;
    draft.message = null;
  });
  const remaining: string[] = [];
  let restored = 0;
  let failed = 0;
  let unknown = 0;
  for (const id of ids) {
    if (!sessionOpCurrent(op)) return;
    try {
      const result = await api("/v1/outbox/" + encodeURIComponent(id) + "/restore", {
        method: "POST",
        body: {},
        token: op.token,
        signal: op.signal,
      });
      if (!sessionOpCurrent(op)) return;
      if (result.status === 401) {
        signOut("That token was not accepted. Paste OPERATOR_TOKEN or STATUS_READ_TOKEN again.");
        return;
      }
      if (result.status === 503 && result.data.error === "not_configured") {
        signOut("No operator or read token is configured on this server.");
        return;
      }
      if (result.ok) restored += 1;
      else if (result.invalid) {
        unknown += 1;
        remaining.push(id);
      } else {
        failed += 1;
        remaining.push(id);
      }
    } catch {
      if (!sessionOpCurrent(op)) return;
      unknown += 1;
      remaining.push(id);
    }
  }
  if (!sessionOpCurrent(op)) return;
  update((draft) => {
    draft.undoIds = remaining;
    if (failed || unknown) {
      draft.message = [
        "bad",
        restored +
          " restored, " +
          failed +
          " failed, " +
          unknown +
          " unconfirmed. Undo keeps the records that still need restoration.",
      ];
    } else if (restored) {
      draft.message = ["ok", "Dismissed failures restored."];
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
}

export function tabPanels(overview: Overview) {
  const enabled = overview.monitors.filter((monitor: Monitor) => monitor.enabled);
  const tab = state.tab;
  if (tab === "monitors") return [monitorsCard(overview)];
  if (tab === "security") return securityPanel(overview);
  if (tab === "system") return systemPanel(overview);
  if (state.operator) {
    const now = overview.generatedAt;
    if (tab === "incidents") {
      return [
        incidentsTabIntro(now),
        openIncidentsCard(now),
        timelineCard(now),
        closedIncidentsCard(),
      ];
    }
    if (tab === "notifications")
      return [deliverySummary(deliveryRows()), deliveryCard(), testCard(overview)];
    if (tab === "settings") return settingsPanel();
  }
  return [
    operatorBanner(overview, enabled),
    overview.monitors.length === 0
      ? card(
          "Add your first service",
          null,
          <p className="empty">
            No monitor is configured yet. <a href="/setup">Set up a project</a>
          </p>,
        )
      : null,
    overviewMetrics(overview, enabled),
    overviewCommand(overview, enabled),
    overview.monitors.length ? estateSection(overview) : null,
  ];
}

/* The queue beside the posture. With nothing queued the posture takes
     the width, and the queue is one line that says what was checked. */
export function overviewCommand(overview: Overview, enabled: Monitor[]) {
  const queue = exceptionsSection(overview, enabled);
  if (queue) {
    return (
      <div className="command">
        <div className="column">
          {queue}
          {recentContext()}
        </div>
        {postureSection(overview, enabled)}
      </div>
    );
  }
  const clear = operatorHealth(overview, enabled).kind === "ok";
  return [
    <p className="quiet-line" role="status">
      <strong>Needs attention</strong>
      {clear
        ? state.operator
          ? "Nothing is queued. Monitors, scheduler, incidents and delivery evidence were all read."
          : "Nothing in the read-only monitor view is queued."
        : "Nothing is queued, but the summary above is not an all-clear."}
    </p>,
    postureSection(overview, enabled, true),
    recentContext(),
  ];
}

export function installationPills(overview: Overview) {
  const scheduler = overview.scheduler || {};
  const held = ev("overview") === "current";
  const stale = overview.monitoringEnabled && (scheduler.state === "stale" || !held);
  return [
    status(
      !overview.monitoringEnabled || stale ? "warn" : "ok",
      !overview.monitoringEnabled ? "Checks off" : stale ? "Checks stale" : "Checks on",
    ),
    status(
      overview.alertsEnabled ? "ok" : "warn",
      overview.alertsEnabled ? "Alerts on" : "Alerts off",
    ),
  ];
}

export { bootFailed };

export function LoadingDashboard() {
  const { state } = useOperator();
  return (
    <main className="page" id="dashboard-main" aria-busy={state.bootError ? "false" : "true"}>
      {brand("compact")}
      {state.bootError
        ? [
            notice(
              "bad",
              state.bootError +
                " The console has no data to show yet. It tries again every minute.",
            ),
            <div className="row">
              <button
                key={"refresh"}
                type="button"
                className="primary"
                data-key="refresh"
                disabled={state.busy}
                onClick={() => refresh(true)}
              >
                Try again
              </button>
              <button key={"signout"} type="button" data-key="signout" onClick={() => signOut("")}>
                Sign out
              </button>
            </div>,
          ]
        : [
            <div className="skeleton skeleton-nav" />,
            <div className="skeleton skeleton-banner" />,
            <div className="skeleton skeleton-card" />,
            <p className="muted small" role="status">
              Loading dashboard…
            </p>,
          ]}
    </main>
  );
}

export function sectionTitle() {
  const tab = DASHBOARD_TABS.find(([id]) => id === state.tab);
  return tab &&
    (state.operator || ["incidents", "notifications", "settings"].indexOf(tab[0]) === -1)
    ? tab[1]
    : "Overview";
}

export function pageNotices() {
  const notices = [evidenceNotice()];
  if (state.message) {
    notices.push(
      state.message.length > 2 ? (
        <p className="notice bad pinned" role="alert">
          {String(state.message[1] ?? "")}
          {explainNode(state.message[2])}.
        </p>
      ) : (
        notice(String(state.message[0]) + " pinned", String(state.message[1] ?? ""))
      ),
    );
  }
  if (state.undoIds.length) {
    notices.push(
      <p className="notice ok" role="status">
        <span className="grow">Dismissed.</span>
        <button
          key={"undo-dismiss"}
          type="button"
          data-key="undo-dismiss"
          disabled={state.acting}
          onClick={() => {
            void undoDismissed();
          }}
        >
          Undo
        </button>
      </p>,
    );
  }
  if (!state.operator) {
    /* The Overview banner says the same when nothing else is wrong. */
    const said =
      state.tab === "overview" &&
      server.overview() !== null &&
      /operator token/.test(
        operatorHealth(
          server.overview()!,
          server.overview()!.monitors.filter((monitor) => monitor.enabled),
        ).text,
      );
    if (!said) {
      notices.push(
        notice(
          "plain",
          "Signed in with the read token. Incidents, failed alerts and actions need the operator token.",
        ),
      );
    }
  }
  return notices;
}

export function DashboardView() {
  const { state } = useOperator();
  const overview = server.overview();
  if (!overview) return <LoadingDashboard />;
  const home = (kind: string, ...marks: import("react").ReactNode[]) => (
    <a
      className={kind}
      href="#overview"
      aria-label="Watchdog by NostrMash"
      onClick={(event) => {
        event.preventDefault();
        navigate("overview");
      }}
    >
      {marks}
    </a>
  );
  return (
    <div className={"shell" + (state.collapsed ? " collapsed" : "")}>
      <a className="skip" href="#dashboard-main">
        Skip to content
      </a>
      <aside className="sidebar">
        {home("sidebar-brand", brand("compact"), brand("mark"))}
        {navBar()}
        <div className="sidebar-foot">
          <button
            key={"collapse"}
            type="button"
            data-key="collapse"
            aria-expanded={state.collapsed ? "false" : "true"}
            aria-label={state.collapsed ? "Expand sidebar" : "Collapse sidebar"}
            onClick={() => {
              update((draft) => {
                draft.collapsed = !draft.collapsed;
              });
            }}
          >
            {icon(state.collapsed ? "expand" : "collapse")}
            <span className="nav-label">Collapse</span>
          </button>
        </div>
      </aside>
      <div className="workspace">
        <header className="topbar">
          {home("topbar-brand", brand("compact"))}
          <div className="grow">
            <h1 id="section-heading" tabIndex={-1}>
              {sectionTitle()}
            </h1>
            <div className="context-line">
              <span>{state.operator ? "Operator" : "Read-only"}</span>
              <span>
                {ev("overview") === "current" ? "Updated " : "Last successful read "}
                {since(server.evidence().overview.observedAt || overview.generatedAt, Date.now())}
              </span>
              {installationPills(overview)}
            </div>
          </div>
          <div className="topbar-actions">
            <ThemeButton />
            <button
              key={"refresh"}
              type="button"
              data-key="refresh"
              disabled={state.busy}
              aria-busy={state.busy ? "true" : "false"}
              title="Refresh (R)"
              onClick={() => refresh(true)}
            >
              {icon("refresh")}Refresh
            </button>
            <button
              key={"signout"}
              type="button"
              className="quiet"
              data-key="signout"
              onClick={() => signOut("")}
            >
              Sign out
            </button>
          </div>
        </header>
        <MobileNav />
        <main className="page" id="dashboard-main">
          {pageNotices()}
          {tabPanels(overview)}
          <p id="live" className="live" role="status">
            {state.message ? String(state.message[1] ?? "") : ""}
          </p>
          <ConfirmDialog />
        </main>
      </div>
    </div>
  );
}

/* Redraws the dashboard and gives the focus back to the control that had it. */
