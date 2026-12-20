import type { JsonObject } from "../api/contracts";
import { overviewSchema, parseBody } from "../api/schemas";
import { TOKEN_KEY, explain } from "../ui/core";
import { queryClient, resetOperatorQueries } from "../query/client";
import * as server from "../query/server";
import {
  fetchDeliveries,
  fetchDiagnostics,
  fetchFailed,
  fetchHistory,
  fetchIncidents,
  fetchOverview,
  fetchTransports,
  fetchUptime,
  OperatorAuthError,
} from "../query/fetchers";
import { operatorKeys } from "../query/keys";
import { api } from "./api";
import {
  beginSession as openSession,
  currentGeneration,
  currentSession,
  endSession,
  publish,
  restoreFocus,
  state,
  update,
} from "./operator";
import { freshEvidence, freshManage } from "./operator-state";
import { loadAlertReadiness, loadInstallation, loadManage } from "./settings-data";
import { captureSessionOp, sessionOpCurrent, type SessionOp } from "./session-op";
import { freshOperatorState } from "./operator-state";
import type { Overview } from "./types";

export { currentGeneration, currentSession, restoreFocus, state, update };
export { api } from "./api";

let messageTimer: ReturnType<typeof setTimeout> | null = null;

function clearMessageTimer() {
  if (messageTimer) {
    clearTimeout(messageTimer);
    messageTimer = null;
  }
}

function stillCurrent(generation: number, session: string) {
  return generation === currentGeneration() && session === currentSession();
}

function opCurrent(op: SessionOp) {
  return sessionOpCurrent(op);
}

function expireSession(op: SessionOp, status: number, error: unknown) {
  if (!opCurrent(op)) return true;
  if (status === 401) {
    signOut("That token was not accepted. Paste OPERATOR_TOKEN or STATUS_READ_TOKEN again.");
    return true;
  }
  if (status === 503 && error === "not_configured") {
    signOut("No operator or read token is configured on this server.");
    return true;
  }
  return false;
}
export const view = "operator";

export function beginSession() {
  const token = state.token;
  const theme = state.theme;
  const collapsed = state.collapsed;
  const publicStatus = state.publicStatus;
  const tab = state.tab;
  const settingsSection = state.settingsSection;
  const signingIn = state.signingIn;
  openSession();
  resetOperatorQueries();
  update((draft) => {
    Object.assign(draft, freshOperatorState(), {
      token,
      theme,
      collapsed,
      publicStatus,
      tab,
      settingsSection,
      signingIn,
    });
  });
}

export function bootFailed(text: string) {
  if (state.signingIn) {
    signOut(text + " Nothing was signed in.");
    return;
  }
  update((draft) => {
    draft.bootError = text;
  });
}

/* ---------------------------------------------------------------- */
/* Operator dashboard                                                */
/* ---------------------------------------------------------------- */

export const STATUS: Record<string, [string, string]> = {
  healthy: ["ok", "Healthy"],
  degraded: ["warn", "Degraded"],
  down: ["bad", "Down"],
  misconfigured: ["warn", "Misconfigured"],
  unknown: ["", "Unknown"],
  disabled: ["plain", "Disabled"],
};

export const SEVERITY: Record<string, string> = { critical: "bad", warning: "warn", info: "" };

export const SILENCE_CHOICES: Array<[number, string]> = [
  [60, "1 hour"],
  [240, "4 hours"],
  [1440, "24 hours"],
  [10080, "7 days"],
];

export const MAINTENANCE_CHOICES: Array<[number, string]> = [
  [30, "30 minutes"],
  [60, "1 hour"],
  [240, "4 hours"],
  [1440, "24 hours"],
];

export const TRANSPORTS: Array<[string, string]> = [
  ["nip17", "Nostr direct message (NIP-17)"],
  ["marmot", "Marmot group"],
  ["telegram", "Telegram"],
  ["webhook", "Webhook"],
  ["email", "Email"],
  ["secondary_webhook", "Secondary webhook"],
];

export const MONITOR_COLUMNS: Array<[string, string]> = [
  ["Monitor", "name"],
  ["Availability", ""],
  ["Security", "optional-2"],
  ["Last check", "num right optional"],
  ["Latency", "num right"],
  ["Daily uptime, 90 days", "uptime"],
  ["30 days", "num right"],
  ["90 days", "num right optional-2"],
];

export const CHECK_COLUMNS: Array<[string, string]> = [
  ["Checked", "num"],
  ["Result", ""],
  ["Latency", "num right"],
  ["Error", "mono"],
];

export const INCIDENT_COLUMNS: Array<[string, string]> = [
  ["Monitor", "name"],
  ["Severity", ""],
  ["Opened", "num"],
  ["Resolved", "num optional"],
  ["Lasted", "num right"],
  ["Closed because", "optional-2"],
];

/* How many refreshes pass between reloads of the daily totals. */
export const DAILY_EVERY = 10;
/* The newest resolved incidents that are loaded. The server says when more exist. */
export const CLOSED_LIMIT = 100;
/* The server lists at most this many stored delivery attempts. */
export const ATTEMPT_LIMIT = 40;
export const SETTINGS_SECTIONS = ["services", "alerts", "credentials", "installation", "history"];

/* Every read the console depends on. Each keeps its own evidence, so one
     failed request marks one source and leaves the others as they are. */
export const SOURCES = {
  overview: "monitors",
  daily: "90-day uptime",
  incidents: "open incidents",
  closed: "resolved incidents",
  failed: "delivery failures",
  dismissed: "dismissed failures",
  deliveries: "delivery attempts",
  catalog: "the catalog",
  transports: "transport health",
  diagnostics: "heartbeat diagnostics",
  installation: "installation settings",
};

export { freshEvidence, freshManage };

export function readOverview(data: JsonObject): Overview | null {
  const parsed = parseBody(overviewSchema, data);
  return parsed.ok ? (parsed.data as Overview) : null;
}

export const INCIDENT_QUICK_FILTERS: Array<[string, string]> = [
  ["all", "All open"],
  ["critical", "Critical"],
  ["unacked", "Unacknowledged"],
  ["silenced", "Silenced"],
];

export const MONITOR_QUICK_FILTERS: Array<[string, string]> = [
  ["all", "All"],
  ["down", "Down"],
  ["degraded", "Degraded"],
  ["stale", "Stale"],
  ["security", "Security gap"],
  ["maintenance", "Maintenance"],
  ["paused", "Paused"],
];

export const DASHBOARD_TABS: Array<[string, string]> = [
  ["overview", "Overview"],
  ["monitors", "Monitors"],
  ["incidents", "Incidents"],
  ["security", "Security"],
  ["notifications", "Notifications"],
  ["system", "System"],
  ["settings", "Settings"],
];

export function currentRoute() {
  const raw = (location.hash || "#overview").replace(/^#/, "");
  const queryAt = raw.indexOf("?");
  const path = queryAt === -1 ? raw : raw.slice(0, queryAt);
  const query = queryAt === -1 ? "" : raw.slice(queryAt + 1);
  const parts = path.split("/").filter(Boolean);
  const tab = parts[0] || "overview";
  const allowed = DASHBOARD_TABS.some(([id]) => id === tab) || tab === "admin";
  const params = new URLSearchParams(query);
  let monitorId = "";
  if (tab === "monitors" && parts[1]) {
    try {
      monitorId = decodeURIComponent(parts[1]);
    } catch {
      monitorId = parts[1];
    }
  }
  return {
    tab: !allowed ? "overview" : tab === "admin" ? "settings" : tab,
    monitorId,
    settingsSection:
      tab === "admin"
        ? "alerts"
        : parts[1] && SETTINGS_SECTIONS.indexOf(parts[1]) >= 0
          ? parts[1]
          : "services",
    state: params.get("state") || "",
    q: params.get("q") || "",
    project: params.get("project") || "",
  };
}

export function syncRoute() {
  const route = currentRoute();
  update((draft) => {
    draft.tab = route.tab;
    if (route.tab === "monitors" && !route.monitorId) {
      draft.monitorFilterKind = route.state || "all";
      draft.monitorFilter = route.q;
      draft.monitorProject = route.project;
    }
    if (route.tab === "incidents" && route.state) draft.incidentFilter = route.state;
    if (route.tab === "notifications" && route.state) draft.deliveryFilter = route.state;
    if (route.monitorId) {
      draft.monitorFilterKind = "all";
      draft.monitorFilter = "";
      draft.monitorProject = "";
      draft.expanded[route.monitorId] = true;
    }
    if (route.tab === "settings") draft.settingsSection = route.settingsSection;
  });
  if (route.monitorId && !server.detail(route.monitorId).windows) loadDetail(route.monitorId);
  if (route.tab === "system") loadSystem();
  if (route.tab === "settings") {
    loadInstallation();
    if (route.settingsSection === "alerts") loadAlertReadiness();
  }
}

export function focusMonitorRow(monitorId: string) {
  globalThis.requestAnimationFrame(() => {
    const root = document.getElementById("app");
    const control = root?.querySelector('[data-key="toggle:' + monitorId + '"]');
    if (control) control.scrollIntoView({ block: "nearest" });
  });
}

/* The address of the monitor list with the filters that are set. */
export function monitorsHash(change?: { state?: string; project?: string; q?: string }) {
  const next = Object.assign(
    { state: state.monitorFilterKind, project: state.monitorProject, q: state.monitorFilter },
    change || {},
  );
  const params = new URLSearchParams();
  if (next.state && next.state !== "all") params.set("state", next.state);
  if (next.project) params.set("project", next.project);
  if (next.q) params.set("q", next.q);
  const query = params.toString();
  return "monitors" + (query ? "?" + query : "");
}

export function navigate(tab: string, monitorId?: string, filter?: string) {
  let suffix = monitorId ? "/" + encodeURIComponent(monitorId) : "";
  if (!monitorId && filter && filter !== "all") suffix += "?state=" + filter;
  location.hash = tab + suffix;
  syncRoute();
  update((draft) => {
    draft.focusHeading = true;
  });
  if (monitorId) focusMonitorRow(monitorId);
}

/* Safari does not focus a button on click. Remember the last pointer target
   so a confirmation can return focus to the control that opened it. */
let lastPointerTarget: HTMLElement | null = null;
if (typeof document !== "undefined") {
  document.addEventListener(
    "pointerdown",
    (event) => {
      const target = event.target;
      if (!(target instanceof Element)) {
        lastPointerTarget = null;
        return;
      }
      const node = target.closest("button, a[href], [data-key]");
      lastPointerTarget = node instanceof HTMLElement ? node : null;
    },
    true,
  );
}

export function askConfirm(title: string, body: string, label: string, action: () => void) {
  const active = typeof document === "undefined" ? null : document.activeElement;
  const root = typeof document === "undefined" ? null : document.getElementById("app");
  const focused =
    typeof HTMLElement !== "undefined" &&
    active instanceof HTMLElement &&
    root &&
    root.contains(active) &&
    active !== document.body
      ? active
      : lastPointerTarget && root && root.contains(lastPointerTarget)
        ? lastPointerTarget
        : null;
  let confirmReturn = "confirm-return";
  if (focused) {
    if (!focused.dataset.key) focused.setAttribute("data-key", "confirm-return");
    confirmReturn = focused.dataset.key || "confirm-return";
  }
  const op = captureSessionOp();
  update((draft) => {
    draft.confirmReturn = confirmReturn;
    draft.confirm = {
      title: title,
      body: body,
      label: label,
      action: () => {
        if (!sessionOpCurrent(op)) return;
        action();
      },
    };
  });
}

export function storedToken() {
  try {
    return sessionStorage.getItem(TOKEN_KEY) || "";
  } catch {
    return "";
  }
}

export function storeToken(token: string) {
  try {
    if (token) sessionStorage.setItem(TOKEN_KEY, token);
    else sessionStorage.removeItem(TOKEN_KEY);
  } catch {
    /* Storage is unavailable. The token then lasts until the page reloads. */
  }
}

export function signOut(reason?: string) {
  const theme = state.theme;
  const collapsed = state.collapsed;
  const publicStatus = state.publicStatus;
  storeToken("");
  endSession();
  resetOperatorQueries();
  update((draft) => {
    Object.assign(draft, freshOperatorState(), {
      signInError: reason || "",
      theme,
      collapsed,
      publicStatus,
    });
  });
  clearMessageTimer();
}

async function readQuery<T>(
  op: SessionOp,
  key: readonly unknown[],
  load: (signal: AbortSignal) => Promise<T>,
) {
  try {
    await queryClient.fetchQuery({
      queryKey: key,
      queryFn: ({ signal }) => load(signal),
      staleTime: 0,
    });
  } catch (error) {
    if (!opCurrent(op)) return;
    if (error instanceof OperatorAuthError) throw error;
  }
}

export async function refresh(withDaily?: boolean): Promise<boolean> {
  if (!state.token || state.busy) return false;
  update((draft) => {
    draft.busy = true;
  });
  const op = captureSessionOp();
  const sessionId = op.session;
  const token = op.token;
  try {
    let held: Overview | null = null;
    const dailyHeld = Boolean(queryClient.getQueryData(operatorKeys.overview(sessionId, true)));
    const wantDaily =
      Boolean(withDaily) ||
      !dailyHeld ||
      (state.refreshes > 0 && state.refreshes % DAILY_EVERY === 0);
    try {
      held = (await queryClient.fetchQuery({
        queryKey: operatorKeys.overview(sessionId, false),
        queryFn: ({ signal }) => fetchOverview(token, false, signal),
        staleTime: 0,
      })) as Overview;
    } catch (error) {
      if (!opCurrent(op)) return false;
      if (error instanceof OperatorAuthError && error.status === 401) {
        signOut("That token was not accepted. Paste OPERATOR_TOKEN or STATUS_READ_TOKEN again.");
        return false;
      }
      if (error instanceof OperatorAuthError && error.code === "not_configured") {
        signOut("No operator or read token is configured on this server.");
        return false;
      }
      if (!server.overview()) {
        bootFailed("The server answered with unreadable monitoring evidence.");
        return false;
      }
    }
    if (!opCurrent(op)) return false;
    if (wantDaily) {
      try {
        await queryClient.fetchQuery({
          queryKey: operatorKeys.overview(sessionId, true),
          queryFn: ({ signal }) => fetchOverview(token, true, signal),
          staleTime: 0,
        });
      } catch (error) {
        if (!opCurrent(op)) return false;
        if (error instanceof OperatorAuthError && error.status === 401) {
          signOut("That token was not accepted. Paste OPERATOR_TOKEN or STATUS_READ_TOKEN again.");
          return false;
        }
        if (error instanceof OperatorAuthError && error.code === "not_configured") {
          signOut("No operator or read token is configured on this server.");
          return false;
        }
      }
    }
    if (!opCurrent(op)) return false;
    update((draft) => {
      draft.bootError = "";
      draft.refreshes += 1;
      if (!draft.test.projectId && held && held.projects.length > 0) {
        const first = held.projects[0];
        if (first) draft.test.projectId = first.id;
      }
      /* The read token cannot ask for the rest. A failed live read keeps
         the last known operator flag. */
      if (held) draft.operator = held.operator === true;
    });
    if (state.operator) {
      await Promise.all([
        readQuery(op, operatorKeys.incidents(sessionId, "open"), (signal) =>
          fetchIncidents(token, "open", 100, signal),
        ),
        readQuery(op, operatorKeys.incidents(sessionId, "closed"), (signal) =>
          fetchIncidents(token, "closed", CLOSED_LIMIT, signal),
        ),
        readQuery(op, operatorKeys.failed(sessionId, false), (signal) =>
          fetchFailed(token, false, signal),
        ),
        readQuery(op, operatorKeys.failed(sessionId, true), (signal) =>
          fetchFailed(token, true, signal),
        ),
        readQuery(op, operatorKeys.deliveries(sessionId), (signal) =>
          fetchDeliveries(token, signal),
        ),
      ]);
      /* The catalog changes only when the operator changes it, so a poll
           reads it on Settings and otherwise only until it is held. */
      if (!opCurrent(op)) return false;
      if (state.tab === "settings" || state.manage.dirty || !server.evidence().catalog.ok) {
        await loadManage(op);
      }
      if (!opCurrent(op)) return false;
      /* A page opened on Settings asked for these before the token was
           known to be the operator's, so the refresh asks again. */
      if (state.tab === "settings") await loadInstallation(op);
      if (!opCurrent(op)) return false;
      if (state.tab === "settings" && state.settingsSection === "alerts") {
        /* The saved routes show at once. Each project fills in as it answers. */
        await loadAlertReadiness(op);
      }
      if (!opCurrent(op)) return false;
      if (state.tab === "system") await loadSystem(true, op);
    }
    if (!opCurrent(op)) return false;
    if (withDaily) Object.keys(state.expanded).forEach((id) => loadDetail(id, undefined, op));
  } catch (error) {
    if (!opCurrent(op)) return false;
    if (error instanceof OperatorAuthError && error.status === 401) {
      signOut("That token was not accepted. Paste OPERATOR_TOKEN or STATUS_READ_TOKEN again.");
      return false;
    }
    if (error instanceof OperatorAuthError && error.code === "not_configured") {
      signOut("No operator or read token is configured on this server.");
      return false;
    }
    if (!server.overview()) bootFailed("The server could not be reached.");
    return false;
  } finally {
    if (opCurrent(op)) {
      update((draft) => {
        draft.busy = false;
        draft.signingIn = false;
      });
    }
  }
  return opCurrent(op);
}

export async function loadDetail(id: string, before?: number, held?: SessionOp) {
  const previous = state.detail[id];
  if (!previous) {
    update((draft) => {
      draft.detail[id] = { loading: true, pages: [] };
    });
  }
  const older = Boolean(before);
  const failed = () => {
    if (older) return;
    update((draft) => {
      const current = draft.detail[id] || {};
      draft.detail[id] = server.detail(id).windows
        ? Object.assign({}, current, { loading: false, stale: true })
        : { error: "The history could not be loaded.", pages: [] };
    });
  };
  const op = held || captureSessionOp();
  if (!opCurrent(op)) return;
  try {
    const [uptime, history] = await Promise.all([
      older
        ? null
        : queryClient.fetchQuery({
            queryKey: operatorKeys.uptime(op.session, id),
            queryFn: ({ signal }) => fetchUptime(op.token, id, signal),
            staleTime: 0,
          }),
      queryClient.fetchQuery({
        queryKey: operatorKeys.history(op.session, id, before),
        queryFn: ({ signal }) => fetchHistory(op.token, id, before, signal),
        staleTime: 0,
      }),
    ]);
    if (!opCurrent(op)) return;
    if (history && (older || uptime)) {
      update((draft) => {
        const current = draft.detail[id] || {};
        const pages = older ? [...(current.pages || []), before as number] : [];
        draft.detail[id] = {
          loading: false,
          pages,
          loadedAt: older ? current.loadedAt : Date.now(),
        };
      });
    } else failed();
  } catch (error) {
    if (!opCurrent(op)) return;
    if (error instanceof OperatorAuthError) {
      expireSession(op, error.status, error.code);
      return;
    }
    failed();
  }
}

/* Transport health and heartbeat diagnostics are two reads. One can fail
     while the other is current. */
export async function loadSystem(_quiet?: boolean, held?: SessionOp) {
  if (!state.token || !state.operator || state.systemLoading) return;
  const op = held || captureSessionOp();
  if (!opCurrent(op)) return;
  const generation = op.generation;
  const session = op.session;
  update((draft) => {
    draft.systemLoading = true;
  });
  try {
    await Promise.all([
      readQuery(op, operatorKeys.transports(session), (signal) =>
        fetchTransports(op.token, signal),
      ),
      readQuery(op, operatorKeys.diagnostics(session), (signal) =>
        fetchDiagnostics(op.token, signal),
      ),
    ]);
  } catch (error) {
    if (!opCurrent(op)) return;
    if (error instanceof OperatorAuthError) {
      expireSession(op, error.status, error.code);
      return;
    }
  }
  if (!stillCurrent(generation, session) || !opCurrent(op)) return;
  update((draft) => {
    draft.systemLoading = false;
  });
}

export function toggle(id: string) {
  if (state.expanded[id]) {
    update((draft) => {
      delete draft.expanded[id];
    });
    if (state.tab === "monitors" && currentRoute().monitorId === id) {
      location.hash = monitorsHash();
    }
  } else {
    update((draft) => {
      draft.expanded[id] = true;
    });
    loadDetail(id);
  }
}

export function projectName(id?: string) {
  const project = ((server.overview() && server.overview()?.projects) || []).find(
    (item) => item.id === id,
  );
  return project?.name || id || "";
}

export function monitorById(id?: string) {
  return ((server.overview() && server.overview()?.monitors) || []).find((item) => item.id === id);
}

/* A test alert is stored under `test-` and its project id. */
export function monitorName(id?: string) {
  const overview = server.overview() || { monitors: [], projects: [] };
  const monitor = monitorById(id);
  if (monitor) return monitor.name || monitor.id;
  const project = overview.projects.find((item) => "test-" + item.id === id);
  return project ? "Test alert for " + (project.name || project.id) : id || "";
}

export type ActOutcome = "ok" | "failed" | "cancelled" | "unknown";

export async function act(
  label: string,
  done: string,
  path: string,
  body?: unknown,
  held?: SessionOp,
): Promise<boolean> {
  const outcome = await actDetailed(label, done, path, body, held);
  return outcome === "ok";
}

export async function actDetailed(
  label: string,
  done: string,
  path: string,
  body?: unknown,
  held?: SessionOp,
): Promise<ActOutcome> {
  if (state.acting && !held) return "cancelled";
  const op = held || captureSessionOp();
  if (!held) {
    update((draft) => {
      draft.acting = true;
      draft.message = null;
    });
  }
  let outcome: ActOutcome = "failed";
  try {
    const result = await api(path, {
      method: "POST",
      body,
      token: op.token,
      signal: op.signal,
    });
    if (!opCurrent(op)) return "cancelled";
    if (expireSession(op, result.status, result.data.error)) return "cancelled";
    if (result.ok) {
      outcome = "ok";
      update((draft) => {
        draft.message = ["ok", done];
        if (path.indexOf("/v1/outbox/") === 0 && path.indexOf("/ack") !== -1) {
          const id = path.split("/").slice(-2)[0] || "";
          draft.undoIds = [decodeURIComponent(id)];
        }
      });
    } else if (result.invalid) {
      outcome = "unknown";
      update((draft) => {
        draft.message = [
          "bad",
          label + " may already have been applied. The acknowledgement could not be read.",
        ];
      });
    } else {
      update((draft) => {
        draft.message = [
          "bad",
          label + " failed: ",
          typeof result.data.error === "string" ? result.data.error : "HTTP " + result.status,
        ];
      });
    }
  } catch {
    if (!opCurrent(op)) return "cancelled";
    outcome = "unknown";
    update((draft) => {
      draft.message = [
        "bad",
        label +
          " failed: the server could not be reached. The action may already have been applied.",
      ];
    });
  }
  if (!opCurrent(op)) return "cancelled";
  if (!held) {
    const shown = state.message;
    clearMessageTimer();
    messageTimer = setTimeout(() => {
      messageTimer = null;
      if (!opCurrent(op)) return;
      if (state.message === shown) {
        update((draft) => {
          draft.message = null;
        });
      }
    }, 8000);
    try {
      await refresh(false);
    } finally {
      if (opCurrent(op)) {
        update((draft) => {
          draft.acting = false;
        });
      }
    }
  }
  if (!opCurrent(op)) return "cancelled";
  return outcome;
}

export function testOutcome(id: unknown, delivery: unknown): [string, string] {
  if (delivery === "relay_accepted") {
    return [
      "ok",
      "Test alert " +
        id +
        " was sent and the receiving relay or service accepted it. That does not prove it reached a phone.",
    ];
  }
  if (delivery === "failed") {
    return [
      "bad",
      "Test alert " +
        id +
        " was stored, but it could not be delivered. Failed alerts shows the reason.",
    ];
  }
  if (delivery === "queued" || delivery === "retrying") {
    return ["warn", "Test alert " + id + " is waiting to be sent. Its state is " + delivery + "."];
  }
  return ["warn", "Test alert " + id + " was stored. Its delivery state could not be read."];
}

export async function sendTest() {
  if (state.test.sending) return;
  const op = captureSessionOp();
  update((draft) => {
    draft.test.result = null;
    draft.test.sending = true;
  });
  try {
    const result = await api("/v1/diagnostics/test-alert", {
      method: "POST",
      token: op.token,
      signal: op.signal,
      body: { projectId: state.test.projectId, transport: state.test.transport },
    });
    if (!opCurrent(op)) return;
    if (expireSession(op, result.status, result.data.error)) return;
    if (result.ok && result.status === 202) {
      update((draft) => {
        draft.test.result = testOutcome(result.data.alertId, result.data.deliveryState);
      });
    } else if (result.invalid) {
      update((draft) => {
        draft.test.result = [
          "bad",
          "The test alert may already have been stored. The acknowledgement could not be read.",
        ];
      });
    } else if (result.status === 429) {
      update((draft) => {
        draft.test.result = [
          "bad",
          "Not sent. A project may send three test alerts an hour, and this one has used them.",
        ];
      });
    } else {
      update((draft) => {
        draft.test.result = [
          "bad",
          "The test alert was refused: " +
            explain(
              typeof result.data.error === "string" ? result.data.error : "HTTP " + result.status,
            ),
        ];
      });
    }
  } catch {
    if (!opCurrent(op)) return;
    update((draft) => {
      draft.test.result = [
        "bad",
        "The server could not be reached. The test alert may already have been stored.",
      ];
    });
  }
  if (!opCurrent(op)) return;
  update((draft) => {
    draft.test.sending = false;
  });
  await refresh(false);
}

export function render() {
  publish();
}

export function startOperator() {
  update((draft) => {
    draft.token = storedToken();
  });
  if (state.token) beginSession();
  syncRoute();
  const onHash = () => {
    syncRoute();
    update((draft) => {
      draft.focusHeading = true;
    });
    const { monitorId } = currentRoute();
    if (monitorId) focusMonitorRow(monitorId);
  };
  let lastWidth = document.documentElement.clientWidth;
  const onResize = () => {
    if (state.tab !== "incidents" || !server.overview()) return;
    const width = document.documentElement.clientWidth;
    if (width === lastWidth) return;
    lastWidth = width;
    render();
  };
  const onVisible = () => {
    if (!document.hidden && state.token) refresh(false);
  };
  const onFocus = () => {
    if (state.token) refresh(false);
  };
  const onOnline = () => {
    if (state.token) refresh(false);
  };
  const onKey = (event: KeyboardEvent) => {
    if (!state.token || state.busy || state.confirm) return;
    if (event.key !== "r" && event.key !== "R") return;
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    const tag = document.activeElement && document.activeElement.tagName;
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
    event.preventDefault();
    refresh(true);
  };
  globalThis.addEventListener("hashchange", onHash);
  globalThis.addEventListener("resize", onResize);
  document.addEventListener("visibilitychange", onVisible);
  globalThis.addEventListener("focus", onFocus);
  globalThis.addEventListener("online", onOnline);
  document.addEventListener("keydown", onKey);
  refresh(true);
  const status = new AbortController();
  fetch("/status", { credentials: "omit", signal: status.signal }).then(
    (response) => {
      update((draft) => {
        draft.publicStatus = response.ok;
      });
    },
    () => {},
  );
  const poll = globalThis.setInterval(() => {
    const active = document.activeElement;
    const root = document.getElementById("app");
    const inside = Boolean(active && root && root.contains(active));
    const choosing = inside && active instanceof HTMLSelectElement;
    const typing =
      inside &&
      (active instanceof HTMLTextAreaElement ||
        (active instanceof HTMLInputElement && active.getAttribute("type") === "search"));
    if (!document.hidden && !choosing && !typing && !state.confirm) refresh(false);
  }, 60000);
  return () => {
    status.abort();
    globalThis.clearInterval(poll);
    globalThis.removeEventListener("hashchange", onHash);
    globalThis.removeEventListener("resize", onResize);
    document.removeEventListener("visibilitychange", onVisible);
    globalThis.removeEventListener("focus", onFocus);
    globalThis.removeEventListener("online", onOnline);
    document.removeEventListener("keydown", onKey);
  };
}
