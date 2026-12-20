import { useState, type ReactNode } from "react";
import { Sheet } from "../ui/primitives";
import * as L from "../model/model";
import { countPhrase, ago, clock, notice, brand, icon } from "../ui/core";
import type { ChipOption, CountCell, Incident, Monitor, Overview, Scheduler } from "./types";
import { useTheme } from "./session";
import {
  ATTEMPT_LIMIT,
  DASHBOARD_TABS,
  SEVERITY,
  SOURCES,
  beginSession,
  currentRoute,
  navigate,
  refresh,
  state,
  storeToken,
  update,
} from "./store";
import { useOperator } from "./operator";
import * as server from "../query/server";

/* ---------------------------------------------------------------- */
/* Shared pieces                                                     */
/* ---------------------------------------------------------------- */

export function pill(kind: string, text: ReactNode, title?: string | null) {
  return (
    <span className={"pill " + (kind || "")} title={title || undefined}>
      {text}
    </span>
  );
}

export function status(kind: string, text: ReactNode, title?: string | null) {
  return (
    <span className={"status " + (kind || "")} title={title || undefined}>
      {text}
    </span>
  );
}

export function severityPill(incident: Incident) {
  const word = incident.severity || "incident";
  const tone = incident.severity ? SEVERITY[incident.severity as keyof typeof SEVERITY] || "" : "";
  return pill(tone, word.charAt(0).toUpperCase() + word.slice(1));
}

export function glyph(kind: string) {
  return icon(
    kind === "ok" ? "check" : kind === "bad" || kind === "warn" ? "alert" : "info",
    "glyph",
  );
}

/* A moment as local time. The exact UTC time is in the tooltip. */
export function stamp(at: unknown) {
  if (typeof at !== "number") return "\u2014";
  const iso = new Date(at).toISOString();
  return (
    <time dateTime={iso} title={iso.replace("T", " ").slice(0, 19) + " UTC"}>
      {clock(at)}
    </time>
  );
}

/* A moment as an age, for a value that is read again on every refresh. */
export function since(at: unknown, now: number) {
  if (typeof at !== "number") return "never";
  return (
    <time dateTime={new Date(at).toISOString()} title={clock(at)}>
      {ago(at, now)}
    </time>
  );
}

export function banner(kind: string, text: ReactNode) {
  return (
    <div className={"banner " + kind} role="status">
      {glyph(kind)}
      <span>{text}</span>
    </div>
  );
}

export function card(title: ReactNode, head?: ReactNode, ...children: ReactNode[]) {
  return (
    <section className="card">
      <header>
        <h2>{title}</h2>
        {head}
      </header>
      {children}
    </section>
  );
}

export function fact(label: ReactNode, value: ReactNode) {
  return (
    <div className="fact">
      <dt>{label}</dt>
      <dd>{value}</dd>
    </div>
  );
}

export function textLink(text: ReactNode, onclick: () => void, key?: string) {
  return (
    <button
      key={key || null}
      type="button"
      className="text-link"
      data-key={key || null}
      onClick={onclick}
    >
      {text}
    </button>
  );
}

/* Filter buttons. An option is [id, label, count]. A count of zero is dimmed. */
export function chips(
  label: string,
  prefix: string,
  options: ChipOption[],
  active: string,
  pick: (id: string) => void,
) {
  return (
    <div className="chip-row" role="group" aria-label={label}>
      {options.map(([id, text, count]) => (
        <button
          key={prefix + id}
          type="button"
          className={"chip" + (count === 0 && active !== id ? " none" : "")}
          aria-pressed={active === id ? "true" : "false"}
          data-key={prefix + id}
          onClick={() => pick(id)}
        >
          {text}
          {typeof count === "number" ? <span className="count">{String(count)}</span> : null}
        </button>
      ))}
    </div>
  );
}

/* One cell of a summary strip. `cell` comes from the evidence model. */
export function kpi(label: string, cell: CountCell, note?: string, go?: () => void) {
  const tone = !cell.known ? "unknown" : cell.kind || "quiet";
  const body = [
    <span className="label">{label}</span>,
    " ",
    <span className="value">{cell.value}</span>,
    " ",
    <span className="note">{cell.note || note || ""}</span>,
  ];
  return go ? (
    <button
      key={"kpi:" + label}
      type="button"
      className={"kpi " + tone}
      data-key={"kpi:" + label}
      onClick={go}
    >
      {body}
    </button>
  ) : (
    <div className={"kpi " + tone}>{body}</div>
  );
}

/* The width a card has for a drawing, from the layout rules of the shell.
     A chart drawn at this width is shown at its own size, so its text is
     never scaled down with the window. */
export function contentWidth() {
  const full = document.documentElement.clientWidth;
  const side = full > 860 ? (state.collapsed ? 56 : 220) : 0;
  const gutter = full > 1280 ? 24 : full > 860 ? 20 : 16;
  return Math.max(280, Math.min(1680, full - side) - 2 * gutter);
}

export function ev(name: keyof ReturnType<typeof server.evidence>) {
  return L.evidenceState(server.evidence()[name]);
}

export function incidentModel() {
  return L.incidentSummary(
    server.evidence().incidents,
    server.openIncidents(),
    Date.now(),
    server.openTruncated(),
  );
}

export function deliveryModel() {
  return L.deliveryPosture(
    {
      attempts: server.evidence().deliveries,
      failures: server.evidence().failed,
      dismissed: server.evidence().dismissed,
      rows: server.deliveries(),
      failed: server.failed(),
      dismissedRows: server.dismissed(),
      failedCounts: server.failedCounts(),
      limit: ATTEMPT_LIMIT,
    },
    Date.now(),
  );
}

/* A service can be up while its advisory feed is old. That is not a healthy shield. */
export function advisoryGap(monitor: Monitor) {
  return L.coverageGap(monitor);
}

/* The sources one section alone reads, which that section reports at its
     top. Incident and delivery evidence is not here: the Overview banner,
     the posture rows, the navigation badges and the cards of their own
     sections already say when it is stale or was never read. */
export const SOURCE_TAB = {
  catalog: "settings",
  installation: "settings",
  transports: "system",
  diagnostics: "system",
};

/* A server without its catalog seal key refuses every settings route by
     name. That is how the installation is set up, not a refresh that failed. */
export function sealMissing() {
  return (
    state.manage.error === "seal_unconfigured" || state.installationError === "seal_unconfigured"
  );
}

/* Names every source whose latest read did not succeed. */
export function evidenceNotice() {
  if (!server.overview()) return null;
  const now = Date.now();
  if (ev("overview") !== "current") {
    return notice(
      "warn",
      "The latest refresh failed. The last successful observation, from " +
        ago(server.evidence().overview.observedAt, now) +
        ", is shown. It is not a current all-clear.",
    );
  }
  const dailyRead = ev("daily");
  if (dailyRead === "stale" || dailyRead === "unavailable") {
    return notice(
      "warn",
      dailyRead === "stale"
        ? "The latest 90-day uptime read failed. Live monitoring is current. Uptime totals are last known from " +
            ago(server.evidence().daily.observedAt, now) +
            "."
        : "The 90-day uptime totals could not be read. Live monitoring is current.",
    );
  }
  if (!state.operator) return null;
  const lost = [];
  const unsealed = sealMissing();
  for (const name of Object.keys(SOURCE_TAB) as Array<keyof typeof SOURCE_TAB>) {
    if (SOURCE_TAB[name] !== state.tab) continue;
    if (unsealed && SOURCE_TAB[name] === "settings") continue;
    const read = ev(name);
    const held = server.evidence()[name];
    const source = SOURCES[name] || name;
    if (read === "stale") {
      lost.push(source + " (last known " + ago(held?.observedAt, now) + ")");
    } else if (read === "unavailable") lost.push(source + " (never read)");
  }
  return [
    unsealed && state.tab === "settings"
      ? notice(
          "plain",
          "This server has no catalog seal key, so its services, alert routes, credentials and installation settings cannot be read or changed from this page.",
        )
      : null,
    lost.length
      ? notice(
          "warn",
          "Some evidence could not be refreshed: " +
            lost.join(", ") +
            ". Values from those sources are marked and are not current.",
        )
      : null,
  ];
}

export function ThemeButton() {
  const theme = useTheme();
  return (
    <div className="theme-switch" role="group" aria-label="Theme">
      {(["system", "light", "dark"] as const).map((value) => (
        <button
          key={"theme:" + value}
          type="button"
          className="seg"
          data-key={"theme:" + value}
          aria-pressed={theme.theme === value ? "true" : "false"}
          onClick={() => {
            update((draft) => {
              draft.theme = value;
            });
            theme.setTheme(value);
          }}
        >
          {value === "system" ? "System" : value === "light" ? "Light" : "Dark"}
        </button>
      ))}
    </div>
  );
}

export function SignInView() {
  const { state } = useOperator();
  return (
    <div className="signin-shell">
      <section className="card signin">
        <div className="body">
          <a href="/dashboard" aria-label="Watchdog by NostrMash">
            {brand("lockup")}
          </a>
          <h1>Operator console</h1>
          {state.signInError ? notice("bad", state.signInError) : null}
          <form
            onSubmit={(event) => {
              event.preventDefault();
              const input = event.currentTarget.querySelector("input");
              const token = input ? input.value.trim() : "";
              /* A header value cannot carry anything else. */
              if (!/^[\x21-\x7e]+$/.test(token)) {
                update((draft) => {
                  draft.signInError = "A token has no spaces and only ASCII characters.";
                });
                return;
              }
              update((draft) => {
                draft.token = token;
                draft.signInError = "";
                draft.signingIn = true;
              });
              storeToken(token);
              beginSession();
              refresh(true);
            }}
          >
            <label className="field">
              Operator token or read token
              <input
                type={state.tokenVisible ? "text" : "password"}
                name="token"
                autoComplete="current-password"
                required
                spellCheck="false"
              />
            </label>
            <div className="row">
              <button
                type="button"
                className="quiet"
                onClick={() => {
                  update((draft) => {
                    draft.tokenVisible = !draft.tokenVisible;
                  });
                }}
              >
                {state.tokenVisible ? "Hide token" : "Show token"}
              </button>
              <span className="grow" />
              <ThemeButton />
            </div>
            <button className="primary" type="submit" disabled={state.signingIn}>
              {state.signingIn ? "Signing in\u2026" : "Sign in"}
            </button>
            <p className="small muted">
              Paste OPERATOR_TOKEN, or STATUS_READ_TOKEN for a read-only view. It stays in this tab
              until you sign out or close it, and is sent only to this server.
            </p>
            {state.publicStatus ? (
              <p className="small">
                <a href="/status">Public status page</a>
              </p>
            ) : null}
          </form>
        </div>
      </section>
    </div>
  );
}

export function runningOf(monitors: Monitor[]) {
  return monitors.filter((monitor) => monitor.enabled && !monitor.maintenance);
}

export function revisionDrift(scheduler: Scheduler) {
  return (
    typeof scheduler.catalogRevision === "number" &&
    typeof scheduler.headRevision === "number" &&
    scheduler.catalogRevision !== scheduler.headRevision
  );
}

/* The one sentence at the top of the overview. The first thing that is
     wrong, or not known, decides it. */
export function operatorHealth(overview: Overview, monitors: Monitor[]) {
  const now = Date.now();
  const running = runningOf(monitors);
  const down = running.filter((monitor) => monitor.status === "down").length;
  const stale = running.filter((monitor) => monitor.stale).length;
  const unsettled = running.filter((monitor) => {
    const key = L.availabilityOf(monitor).key;
    return (
      key === "unknown" || key === "misconfigured" || key === "degraded" || key === "unrecognized"
    );
  }).length;
  const scheduler = overview.scheduler || {};
  const incidents = incidentModel();
  const delivery = deliveryModel();
  if (ev("overview") !== "current") {
    return {
      kind: "warn",
      text:
        "Monitor evidence is not current. The last successful observation, from " +
        ago(server.evidence().overview.observedAt, now) +
        ", is shown and is not a current all-clear.",
    };
  }
  if (!overview.monitoringEnabled) {
    return {
      kind: "warn",
      text: "Monitoring is off. Checks are not running until you enable them.",
    };
  }
  if (scheduler.state === "uninitialized") {
    return {
      kind: "warn",
      text: "The scheduler has not completed a check cycle yet. Open System for details.",
    };
  }
  if (scheduler.state === "stale") {
    return {
      kind: "bad",
      text: "The scheduler has not finished a successful check cycle recently. Open System for details.",
    };
  }
  if (running.length === 0) {
    return {
      kind: "warn",
      text: "No enabled monitor is running. An empty or paused catalog is not an all-clear.",
    };
  }
  if (down > 0) {
    const open = state.operator && incidents.state === "current" ? incidents.counts.open : 0;
    return {
      kind: "bad",
      text:
        countPhrase(down, "monitor is", "monitors are") +
        " down" +
        (open ? " and " + countPhrase(open, "incident is", "incidents are") + " open" : "") +
        ".",
    };
  }
  if (state.operator && incidents.state !== "current") {
    return { kind: incidents.kind, text: incidents.text };
  }
  if (state.operator && incidents.counts.open > 0) {
    return {
      kind: incidents.kind,
      text: incidents.text + " Review incidents and acknowledge or silence reminders.",
    };
  }
  if (state.operator && delivery.active > 0) {
    return {
      kind: "bad",
      text:
        countPhrase(delivery.active, "alert is", "alerts are") +
        " still queued or retrying in the outbox.",
    };
  }
  if (state.operator && !delivery.current) {
    return {
      kind: delivery.kind,
      text:
        "Delivery evidence is not current. " +
        delivery.detail +
        ". Relay acceptance cannot be assumed.",
    };
  }
  if (state.operator && delivery.label.indexOf("Unrecognized") === 0) {
    return {
      kind: "warn",
      text: "A stored delivery uses an unrecognized state. That is not a successful delivery.",
    };
  }
  if (unsettled > 0) {
    return {
      kind: "warn",
      text:
        countPhrase(unsettled, "monitor is", "monitors are") +
        " degraded, misconfigured, unknown, or unrecognized.",
    };
  }
  if (stale > 0) {
    return {
      kind: "warn",
      text:
        countPhrase(stale, "monitor lacks", "monitors lack") + " a recent check inside its window.",
    };
  }
  if (!overview.alertsEnabled) {
    return {
      kind: "warn",
      text: "Alerting is paused. Failures can still be recorded, but pages are not sent.",
    };
  }
  const advisory = running.filter(advisoryGap).length;
  if (advisory > 0) {
    return {
      kind: "warn",
      text:
        countPhrase(advisory, "service lacks", "services lack") +
        " complete vendor security coverage.",
    };
  }
  if (state.operator && delivery.failed > 0) {
    return {
      kind: "warn",
      text:
        countPhrase(delivery.failed, "terminal delivery failure", "terminal delivery failures") +
        " on record.",
    };
  }
  if (revisionDrift(scheduler)) {
    return {
      kind: "warn",
      text: "The executed catalog revision differs from the published revision. Open System for details.",
    };
  }
  if (!state.operator) {
    return {
      kind: "ok",
      text: "Running monitors are current. Incident and delivery evidence need the operator token.",
    };
  }
  return {
    kind: "ok",
    text: "Infrastructure is current, monitoring is fresh, and no open incident or delivery failure is recorded.",
  };
}

export function operatorBanner(overview: Overview, monitors: Monitor[]) {
  const health = operatorHealth(overview, monitors);
  return banner(health.kind, health.text);
}

export function navAttention(tabId: string) {
  if (!state.operator) return null;
  if (tabId === "incidents") return incidentModel().badge;
  if (tabId === "notifications") return deliveryModel().badge;
  return null;
}

export function navLinks(tab: string) {
  return DASHBOARD_TABS.filter(
    ([id]) => state.operator || id === "overview" || id === "monitors",
  ).map(([id, label]) => {
    const badge = navAttention(id);
    return (
      <a
        href={"#" + id}
        className={id === tab ? "active" : ""}
        aria-current={id === tab ? "page" : undefined}
        title={state.collapsed ? label : undefined}
        onClick={(event) => {
          event.preventDefault();
          navigate(id);
        }}
      >
        {icon(id)}
        <span className="nav-label">{label}</span>
        {badge ? (
          <span className={"nav-badge " + badge.kind} aria-hidden="true">
            {badge.text}
          </span>
        ) : null}
        {badge ? <span className="sr">{", " + badge.label}</span> : null}
      </a>
    );
  });
}

export function navBar() {
  const { tab } = currentRoute();
  return (
    <nav className="nav" aria-label="Sections">
      {navLinks(tab)}
    </nav>
  );
}

export function MobileNav() {
  const { tab } = currentRoute();
  const [open, setOpen] = useState(false);
  const current = DASHBOARD_TABS.find(([id]) => id === tab);
  const incidents = navAttention("incidents");
  const notifications = navAttention("notifications");
  return (
    <nav className="mobile-nav" aria-label="Sections">
      <button
        type="button"
        className="mobile-nav-toggle"
        data-key="mobile-nav"
        aria-expanded={open ? "true" : "false"}
        aria-controls="mobile-nav-sheet"
        onClick={() => setOpen(true)}
      >
        {icon(tab)}
        <span>{current ? current[1] : "Sections"}</span>
        {incidents ? (
          <span className={"nav-badge " + incidents.kind} aria-label={incidents.label}>
            {incidents.text}
          </span>
        ) : null}
        {notifications ? (
          <span className={"nav-badge " + notifications.kind} aria-label={notifications.label}>
            {notifications.text}
          </span>
        ) : null}
        <span className="muted">All sections</span>
      </button>
      <Sheet open={open} title="Sections" onClose={() => setOpen(false)}>
        <div id="mobile-nav-sheet" className="mobile-nav-list" onClick={() => setOpen(false)}>
          {navLinks(tab)}
        </div>
      </Sheet>
    </nav>
  );
}
