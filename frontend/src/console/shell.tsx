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
  mobileNav,
  navBar,
  operatorBanner,
  operatorHealth,
  since,
  status,
  themeButton,
} from "./pieces";
import { securityPanel } from "./security";
import { settingsPanel } from "./settings";
import { DASHBOARD_TABS, api, navigate, refresh, render, signOut, state } from "./store";
import { systemPanel } from "./system";

/* ---------------------------------------------------------------- */
/* Shell                                                             */
/* ---------------------------------------------------------------- */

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

/* The first read failed. A stored token is kept, because a server that
     is briefly away is not a reason to sign the operator out. */
export function bootFailed(text: string) {
  if (state.signingIn) {
    signOut(text + " Nothing was signed in.");
    return;
  }
  state.bootError = text;
}

export function loadingDashboard() {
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
          onClick={async () => {
            const ids = state.undoIds.slice();
            state.undoIds = [];
            for (const id of ids) {
              await api("/v1/outbox/" + encodeURIComponent(id) + "/restore", {
                method: "POST",
                body: {},
              });
            }
            await refresh(false);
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
      state.overview !== null &&
      /operator token/.test(
        operatorHealth(
          state.overview,
          state.overview.monitors.filter((monitor) => monitor.enabled),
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

export function dashboardView() {
  const overview = state.overview;
  if (!overview) return loadingDashboard();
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
              state.collapsed = !state.collapsed;
              render();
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
                {since(state.evidence.overview.observedAt || overview.generatedAt, Date.now())}
              </span>
              {installationPills(overview)}
            </div>
          </div>
          <div className="topbar-actions">
            {themeButton()}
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
        {mobileNav()}
        <main className="page" id="dashboard-main">
          {pageNotices()}
          {tabPanels(overview)}
          <p id="live" className="live" role="status">
            {state.message ? String(state.message[1] ?? "") : ""}
          </p>
          {confirmDialog()}
        </main>
      </div>
    </div>
  );
}

export function confirmDialog() {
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
      aria-labelledby="confirm-title"
      onCancel={(event) => {
        event.preventDefault();
        close();
      }}
    >
      <h2 id="confirm-title">{pending.title}</h2>
      <p>{pending.body}</p>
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

/* Redraws the dashboard and gives the focus back to the control that had it. */
