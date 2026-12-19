import { readObject, type JsonObject } from "../api/contracts";
import { overviewSchema, parseBody } from "../api/schemas";
import * as L from "../model/model";
import { TOKEN_KEY, explain, storedTheme } from "../ui/core";
import { queryClient, resetOperatorQueries } from "../query/client";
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
import { loadAlertReadiness, loadInstallation, loadManage } from "./settings";
import { bootFailed } from "./shell";
import type {
  Delivery,
  FailedAlert,
  Incident,
  ManageState,
  MonitorDetail,
  OperatorState,
  Overview,
} from "./types";

const listeners = new Set<() => void>();
let version = 0;

export function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function storeVersion() {
  return version;
}

export const view = "operator";
export let pendingFocus: {
  key?: string;
  selection: [number, number] | null;
  moveHeading?: boolean;
  back?: string;
} | null = null;
let started = false;
let sessionId = "anonymous";
let sessionSerial = 0;
let refreshGeneration = 0;

export function currentSession() {
  return sessionId;
}

export function beginSession() {
  sessionSerial += 1;
  sessionId = "s" + sessionSerial;
  refreshGeneration += 1;
  resetOperatorQueries();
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

export function freshEvidence(): OperatorState["evidence"] {
  return {
    overview: L.emptyEvidence(),
    incidents: L.emptyEvidence(),
    closed: L.emptyEvidence(),
    failed: L.emptyEvidence(),
    dismissed: L.emptyEvidence(),
    deliveries: L.emptyEvidence(),
    catalog: L.emptyEvidence(),
    transports: L.emptyEvidence(),
    diagnostics: L.emptyEvidence(),
    installation: L.emptyEvidence(),
  };
}

export function freshManage(): ManageState {
  return {
    revision: null,
    layer: null,
    revisions: [],
    credentials: [],
    credentialsKnown: false,
    note: "",
    noteKind: "",
    archiveText: "",
    draft: {},
    fieldErrors: {},
    error: "",
    rosterPhase: "",
    editingRoute: "",
    dirty: false,
  };
}

export function readOverview(data: JsonObject): Overview | null {
  const parsed = parseBody(overviewSchema, data);
  return parsed.ok ? (parsed.data as Overview) : null;
}

export const state: OperatorState = {
  token: "",
  signInError: "",
  bootError: "",
  signingIn: false,
  tokenVisible: false,
  publicStatus: false,
  settingsSection: "services",
  operator: true,
  overview: null,
  daily: {},
  firstDay: 0,
  openIncidents: [],
  closedIncidents: [],
  closedTruncated: false,
  failed: [],
  dismissed: [],
  failedCounts: { active: 0, dismissed: 0 },
  deliveries: [],
  expanded: {},
  detail: {},
  silence: {},
  maintenance: {},
  message: null,
  busy: false,
  /* One operator action at a time, so a double click cannot start two windows. */
  acting: false,
  refreshes: 0,
  test: { projectId: "", transport: "nip17", result: null, sending: false },
  manage: freshManage(),
  tab: "overview",
  monitorFilter: "",
  monitorFilterKind: "all",
  monitorProject: "",
  incidentFilter: "all",
  confirm: null,
  confirmReturn: "",
  focusHeading: false,
  undoIds: [],
  dismissPick: {},
  readiness: {},
  maintenanceNote: {},
  system: { transports: null, diagnostics: null },
  installation: null,
  installationError: "",
  deliveryFilter: "all",
  theme: storedTheme(),
  collapsed: false,
  timelineRange: "",
  timelineAll: false,
  closedShown: 20,
  attentionAll: false,
  settingsFormOpen: false,
  evidence: freshEvidence(),
  expandedDelivery: {},
  expandedSecurity: {},
  renaming: "",
};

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
  state.tab = route.tab;
  if (route.tab === "monitors" && !route.monitorId) {
    state.monitorFilterKind = route.state || "all";
    state.monitorFilter = route.q;
    state.monitorProject = route.project;
  }
  if (route.tab === "incidents" && route.state) state.incidentFilter = route.state;
  if (route.tab === "notifications" && route.state) state.deliveryFilter = route.state;
  if (route.monitorId) {
    state.monitorFilterKind = "all";
    state.monitorFilter = "";
    state.monitorProject = "";
    state.expanded[route.monitorId] = true;
    if (!state.detail[route.monitorId]) loadDetail(route.monitorId);
  }
  if (route.tab === "system") loadSystem();
  if (route.tab === "settings") {
    state.settingsSection = route.settingsSection;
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
  state.focusHeading = true;
  render();
  if (monitorId) focusMonitorRow(monitorId);
}

export function askConfirm(title: string, body: string, label: string, action: () => void) {
  const active = document.activeElement;
  const root = document.getElementById("app");
  if (active instanceof HTMLElement && root && root.contains(active)) {
    if (!active.dataset.key) active.setAttribute("data-key", "confirm-return");
    state.confirmReturn = active.dataset.key || "confirm-return";
  }
  state.confirm = { title: title, body: body, label: label, action: action };
  render();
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

export async function api(
  path: string,
  options?: { method?: string; body?: unknown },
): Promise<{ status: number; ok: boolean; data: JsonObject }> {
  const request = options || {};
  const headers: Record<string, string> = { authorization: "Bearer " + state.token };
  let body: string | undefined;
  if (request.body !== undefined) {
    headers["content-type"] = "application/json";
    body = JSON.stringify(request.body);
  }
  const response = await fetch(path, {
    method: request.method || "GET",
    headers,
    body,
    cache: "no-store",
    credentials: "omit",
  });
  /* A refusal from a runtime may be plain text. Its status says enough.
     A body that is not a JSON object is not evidence. */
  const parsed = await response.json().catch(() => null);
  const data = readObject(parsed);
  return { status: response.status, ok: response.ok && data !== null, data: data || {} };
}

export function signOut(reason?: string) {
  storeToken("");
  sessionId = "anonymous";
  refreshGeneration += 1;
  resetOperatorQueries();
  Object.assign(state, {
    token: "",
    signInError: reason || "",
    bootError: "",
    signingIn: false,
    overview: null,
    daily: {},
    openIncidents: [],
    closedIncidents: [],
    closedTruncated: false,
    failed: [],
    dismissed: [],
    failedCounts: { active: 0, dismissed: 0 },
    deliveries: [],
    evidence: freshEvidence(),
    readiness: {},
    system: { transports: null, diagnostics: null },
    installation: null,
    installationError: "",
    expanded: {},
    expandedDelivery: {},
    expandedSecurity: {},
    dismissPick: {},
    undoIds: [],
    detail: {},
    message: null,
    refreshes: 0,
    monitorFilterKind: "all",
    monitorFilter: "",
    monitorProject: "",
    incidentFilter: "all",
    manage: freshManage(),
    confirm: null,
  });
  render();
}

export function mark(name: keyof OperatorState["evidence"], ok: boolean) {
  state.evidence[name] = L.applyEvidence(state.evidence[name], { ok: ok }, Date.now());
  return ok;
}

/* Reads one source. A request that cannot be made is a failed read of
     that source, not a failure of the whole refresh. */
export async function read(
  name: keyof OperatorState["evidence"],
  path: string,
  keep: (data: JsonObject) => boolean | void,
) {
  let result;
  try {
    result = await api(path);
  } catch {
    result = { ok: false, status: 0, data: {} };
  }
  if (!result.ok) {
    mark(name, false);
    return result;
  }
  const kept = keep(result.data);
  mark(name, kept !== false);
  return result;
}

/* Nothing was read in this cycle, so nothing that is held is current. */
export function markAllFailed() {
  for (const name of Object.keys(SOURCES) as Array<keyof OperatorState["evidence"]>) {
    if (state.evidence[name].tried || name === "overview") mark(name, false);
  }
  for (const id of Object.keys(state.readiness)) {
    const slot = state.readiness[id];
    if (!slot) continue;
    slot.evidence = L.applyEvidence(slot.evidence, { ok: false }, Date.now());
  }
}

async function readQuery<T>(
  name: keyof OperatorState["evidence"],
  key: readonly unknown[],
  load: (signal: AbortSignal) => Promise<T>,
  keep: (data: T) => void,
) {
  const generation = refreshGeneration;
  try {
    const data = await queryClient.fetchQuery({
      queryKey: key,
      queryFn: ({ signal }) => load(signal),
      staleTime: 0,
    });
    if (generation !== refreshGeneration) return;
    keep(data);
    mark(name, true);
  } catch (error) {
    if (generation !== refreshGeneration) return;
    if (error instanceof OperatorAuthError) throw error;
    mark(name, false);
  }
}

export async function refresh(withDaily?: boolean) {
  if (!state.token || state.busy) return;
  state.busy = true;
  if (withDaily) render();
  const generation = refreshGeneration;
  try {
    const wantDaily = withDaily || state.refreshes % DAILY_EVERY === 0;
    let held: Overview | null = null;
    try {
      held = (await queryClient.fetchQuery({
        queryKey: operatorKeys.overview(sessionId, Boolean(wantDaily)),
        queryFn: ({ signal }) => fetchOverview(state.token, Boolean(wantDaily), signal),
        staleTime: 0,
      })) as Overview;
    } catch (error) {
      if (generation !== refreshGeneration) return;
      if (error instanceof OperatorAuthError && error.status === 401) {
        signOut("That token was not accepted. Paste OPERATOR_TOKEN or STATUS_READ_TOKEN again.");
        return;
      }
      if (error instanceof OperatorAuthError && error.code === "not_configured") {
        signOut("No operator or read token is configured on this server.");
        return;
      }
      if (!state.overview) bootFailed("The server answered with unreadable monitoring evidence.");
      else markAllFailed();
      return;
    }
    if (generation !== refreshGeneration) return;
    state.bootError = "";
    mark("overview", true);
    state.refreshes += 1;
    state.overview = held;
    if (wantDaily) {
      state.firstDay = held.firstDay || 0;
      state.daily = {};
      for (const monitor of held.monitors) {
        state.daily[monitor.id] = { uptime: monitor.uptime, days: monitor.dailyUptime };
      }
    }
    if (!state.test.projectId && held.projects.length > 0) {
      const first = held.projects[0];
      if (first) state.test.projectId = first.id;
    }
    /* The read token cannot ask for the rest. */
    state.operator = held.operator === true;
    if (state.operator) {
      await Promise.all([
        readQuery(
          "incidents",
          operatorKeys.incidents(sessionId, "open"),
          (signal) => fetchIncidents(state.token, "open", 100, signal),
          (data) => {
            state.openIncidents = data.incidents as Incident[];
            state.openTruncated = data.truncated;
          },
        ),
        readQuery(
          "closed",
          operatorKeys.incidents(sessionId, "closed"),
          (signal) => fetchIncidents(state.token, "closed", CLOSED_LIMIT, signal),
          (data) => {
            state.closedIncidents = data.incidents as Incident[];
            state.closedTruncated = data.truncated;
          },
        ),
        readQuery(
          "failed",
          operatorKeys.failed(sessionId, false),
          (signal) => fetchFailed(state.token, false, signal),
          (data) => {
            state.failed = data.alerts as FailedAlert[];
            state.failedCounts = { active: data.active, dismissed: data.dismissed };
          },
        ),
        readQuery(
          "dismissed",
          operatorKeys.failed(sessionId, true),
          (signal) => fetchFailed(state.token, true, signal),
          (data) => {
            state.dismissed = data.alerts as FailedAlert[];
          },
        ),
        readQuery(
          "deliveries",
          operatorKeys.deliveries(sessionId),
          (signal) => fetchDeliveries(state.token, signal),
          (data) => {
            state.deliveries = data.deliveries as Delivery[];
          },
        ),
      ]);
      /* The catalog changes only when the operator changes it, so a poll
           reads it on Settings and otherwise only until it is held. */
      if (state.tab === "settings" || state.manage.dirty || !state.evidence.catalog.ok) {
        await loadManage();
      }
      /* A page opened on Settings asked for these before the token was
           known to be the operator's, so the refresh asks again. */
      if (state.tab === "settings") await loadInstallation();
      if (state.tab === "settings" && state.settingsSection === "alerts") {
        /* The saved routes show at once. Each project fills in as it answers. */
        await loadAlertReadiness();
      }
      if (state.tab === "system") await loadSystem(true);
    }
    if (withDaily) Object.keys(state.expanded).forEach((id) => loadDetail(id));
  } catch {
    if (!state.overview) bootFailed("The server could not be reached.");
    else markAllFailed();
  } finally {
    state.busy = false;
    state.signingIn = false;
    render();
  }
}

export async function loadDetail(id: string, before?: number) {
  const held = state.detail[id];
  if (!held) {
    state.detail[id] = { loading: true };
    render();
  }
  const older = Boolean(before);
  const failed = () => {
    if (older) return;
    const previous = state.detail[id] || {};
    state.detail[id] = previous.windows
      ? Object.assign({}, previous, { stale: true })
      : { error: "The history could not be loaded." };
  };
  try {
    const generation = refreshGeneration;
    const [uptime, history] = await Promise.all([
      older
        ? null
        : queryClient.fetchQuery({
            queryKey: operatorKeys.uptime(sessionId, id),
            queryFn: ({ signal }) => fetchUptime(state.token, id, signal),
            staleTime: 0,
          }),
      queryClient.fetchQuery({
        queryKey: operatorKeys.history(sessionId, id, before),
        queryFn: ({ signal }) => fetchHistory(state.token, id, before, signal),
        staleTime: 0,
      }),
    ]);
    if (generation !== refreshGeneration) return;
    if (history && (older || uptime)) {
      const previous = state.detail[id] || {};
      state.detail[id] = {
        windows: older ? previous.windows : (uptime?.windows as MonitorDetail["windows"]),
        checks: older ? (previous.checks || []).concat(history.checks) : history.checks,
        days: older ? previous.days : (uptime?.days as MonitorDetail["days"]),
        nextBefore: typeof history.nextBefore === "number" ? history.nextBefore : null,
        loadedAt: older ? previous.loadedAt : Date.now(),
      };
    } else failed();
  } catch {
    failed();
  }
  render();
}

/* Transport health and heartbeat diagnostics are two reads. One can fail
     while the other is current. */
export async function loadSystem(quiet?: boolean) {
  if (!state.token || !state.operator || state.systemLoading) return;
  state.systemLoading = true;
  await Promise.all([
    readQuery(
      "transports",
      operatorKeys.transports(sessionId),
      (signal) => fetchTransports(state.token, signal),
      (data) => {
        state.system.transports = data;
      },
    ),
    readQuery(
      "diagnostics",
      operatorKeys.diagnostics(sessionId),
      (signal) => fetchDiagnostics(state.token, signal),
      (data) => {
        state.system.diagnostics = data;
      },
    ),
  ]);
  state.systemLoading = false;
  if (!quiet) render();
}

export function toggle(id: string) {
  if (state.expanded[id]) {
    delete state.expanded[id];
    if (state.tab === "monitors" && currentRoute().monitorId === id) {
      location.hash = monitorsHash();
    }
  } else {
    state.expanded[id] = true;
    loadDetail(id);
  }
  render();
}

export function projectName(id?: string) {
  const project = ((state.overview && state.overview.projects) || []).find(
    (item) => item.id === id,
  );
  return project?.name || id || "";
}

export function monitorById(id?: string) {
  return ((state.overview && state.overview.monitors) || []).find((item) => item.id === id);
}

/* A test alert is stored under `test-` and its project id. */
export function monitorName(id?: string) {
  const overview = state.overview || { monitors: [], projects: [] };
  const monitor = monitorById(id);
  if (monitor) return monitor.name || monitor.id;
  const project = overview.projects.find((item) => "test-" + item.id === id);
  return project ? "Test alert for " + (project.name || project.id) : id || "";
}

export async function act(label: string, done: string, path: string, body?: unknown) {
  if (state.acting) return false;
  state.acting = true;
  state.message = null;
  render();
  let ok = false;
  try {
    const result = await api(path, { method: "POST", body });
    ok = result.ok;
    if (result.status === 401) {
      state.message = ["bad", label + " needs the operator token."];
    } else if (result.ok) {
      state.message = ["ok", done];
      if (path.indexOf("/ack") !== -1) {
        const id = path.split("/").slice(-2)[0] || "";
        state.undoIds = [decodeURIComponent(id)];
      }
    } else {
      state.message = [
        "bad",
        label + " failed: ",
        typeof result.data.error === "string" ? result.data.error : "HTTP " + result.status,
      ];
    }
  } catch {
    state.message = ["bad", label + " failed: the server could not be reached."];
  }
  const shown = state.message;
  setTimeout(() => {
    if (state.message === shown) {
      state.message = null;
      render();
    }
  }, 8000);
  try {
    await refresh(false);
  } finally {
    state.acting = false;
    render();
  }
  return ok;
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
  state.test.result = null;
  state.test.sending = true;
  render();
  try {
    const result = await api("/v1/diagnostics/test-alert", {
      method: "POST",
      body: { projectId: state.test.projectId, transport: state.test.transport },
    });
    if (result.status === 202) {
      state.test.result = testOutcome(result.data.alertId, result.data.deliveryState);
    } else if (result.status === 429) {
      state.test.result = [
        "bad",
        "Not sent. A project may send three test alerts an hour, and this one has used them.",
      ];
    } else {
      state.test.result = [
        "bad",
        "The test alert was refused: " +
          explain(
            typeof result.data.error === "string" ? result.data.error : "HTTP " + result.status,
          ),
      ];
    }
  } catch {
    state.test.result = ["bad", "The server could not be reached. No test alert was sent."];
  }
  state.test.sending = false;
  await refresh(false);
  render();
}

export function render() {
  const active = document.activeElement;
  const root = document.getElementById("app");
  const field =
    active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement ? active : null;
  pendingFocus = {
    key:
      active instanceof HTMLElement && root && root.contains(active)
        ? active.dataset.key
        : undefined,
    selection:
      field && typeof field.selectionStart === "number"
        ? [field.selectionStart, field.selectionEnd ?? field.selectionStart]
        : null,
  };
  version += 1;
  for (const listener of listeners) listener();
  pendingFocus.moveHeading = state.focusHeading && !state.confirm;
  pendingFocus.back = state.focusReturn;
  state.focusHeading = false;
  state.focusReturn = "";
}

export function restoreFocus() {
  const root = document.getElementById("app");
  if (!root || !pendingFocus) return;
  const { key, selection, moveHeading, back } = pendingFocus;
  pendingFocus = null;
  if (!state.token) {
    const input = root.querySelector("input");
    if (input && document.activeElement !== input) input.focus();
  }
  const dialog = document.getElementById("confirm-dialog");
  if (state.confirm && dialog instanceof HTMLDialogElement && !dialog.open) {
    dialog.showModal();
    const accept = dialog.querySelector('[data-key="confirm-accept"]');
    if (accept instanceof HTMLElement) accept.focus();
    return;
  }
  if (back) {
    const node = root.querySelector('[data-key="' + back + '"]');
    if (node instanceof HTMLElement) node.focus();
    return;
  }
  if (moveHeading) {
    const heading = root.querySelector("#section-heading") || root.querySelector("h2");
    if (heading instanceof HTMLElement) heading.focus({ preventScroll: true });
    return;
  }
  if (!key) return;
  for (const node of root.querySelectorAll("[data-key]")) {
    if (!(node instanceof HTMLElement) || node.dataset.key !== key) continue;
    if (document.activeElement !== node) node.focus({ preventScroll: true });
    if (selection && (node instanceof HTMLInputElement || node instanceof HTMLTextAreaElement)) {
      try {
        node.setSelectionRange(selection[0], selection[1]);
      } catch {
        /* The control has no text selection. */
      }
    }
    break;
  }
}

export function startOperator() {
  if (started) return;
  started = true;
  state.token = storedToken();
  if (state.token) beginSession();
  syncRoute();
  globalThis.addEventListener("hashchange", () => {
    syncRoute();
    state.focusHeading = true;
    render();
    const { monitorId } = currentRoute();
    if (monitorId) focusMonitorRow(monitorId);
  });
  globalThis.addEventListener("resize", () => {
    if (state.tab === "incidents" && state.overview && !state.resizing) {
      state.resizing = true;
      globalThis.requestAnimationFrame(() => {
        state.resizing = false;
        render();
      });
    }
  });
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden && state.token) refresh(false);
  });
  document.addEventListener("keydown", (event) => {
    if (!state.token || state.busy || state.confirm) return;
    if (event.key !== "r" && event.key !== "R") return;
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    const tag = document.activeElement && document.activeElement.tagName;
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
    event.preventDefault();
    refresh(true);
  });
  render();
  refresh(true);
  fetch("/status", { credentials: "omit" }).then(
    (response) => {
      state.publicStatus = response.ok;
      if (!state.token) render();
    },
    () => {},
  );
  setInterval(() => {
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
}
