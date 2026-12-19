(() => {
  "use strict";
  const {
    TOKEN_KEY,
    view,
    app,
    el,
    replace,
    percent,
    duration,
    countPhrase,
    ago,
    clock,
    latency,
    checkTypes,
    kindLabel,
    typePicker,
    explain,
    explainNode,
    svgEl,
    scrub,
    utcTime,
    bars,
    notice,
    tableRow,
    table,
    storedTheme,
    applyTheme,
    brand,
    icon,
  } = document.watchdogUi;
  const L = document.watchdogModel;

  /* ---------------------------------------------------------------- */
  /* Operator dashboard                                                */
  /* ---------------------------------------------------------------- */

  const STATUS = {
    healthy: ["ok", "Healthy"],
    degraded: ["warn", "Degraded"],
    down: ["bad", "Down"],
    misconfigured: ["warn", "Misconfigured"],
    unknown: ["", "Unknown"],
    disabled: ["plain", "Disabled"],
  };

  const SEVERITY = { critical: "bad", warning: "warn", info: "" };

  const SILENCE_CHOICES = [
    [60, "1 hour"],
    [240, "4 hours"],
    [1440, "24 hours"],
    [10080, "7 days"],
  ];

  const MAINTENANCE_CHOICES = [
    [30, "30 minutes"],
    [60, "1 hour"],
    [240, "4 hours"],
    [1440, "24 hours"],
  ];

  const TRANSPORTS = [
    ["nip17", "Nostr direct message (NIP-17)"],
    ["marmot", "Marmot group"],
    ["telegram", "Telegram"],
    ["webhook", "Webhook"],
    ["email", "Email"],
    ["secondary_webhook", "Secondary webhook"],
  ];

  const MONITOR_COLUMNS = [
    ["Monitor", "name"],
    ["Availability", ""],
    ["Security", "optional-2"],
    ["Last check", "num right optional"],
    ["Latency", "num right"],
    ["Daily uptime, 90 days", "uptime"],
    ["30 days", "num right"],
    ["90 days", "num right optional-2"],
  ];

  const CHECK_COLUMNS = [
    ["Checked", "num"],
    ["Result", ""],
    ["Latency", "num right"],
    ["Error", "mono"],
  ];

  const INCIDENT_COLUMNS = [
    ["Monitor", "name"],
    ["Severity", ""],
    ["Opened", "num"],
    ["Resolved", "num optional"],
    ["Lasted", "num right"],
    ["Closed because", "optional-2"],
  ];

  /* How many refreshes pass between reloads of the daily totals. */
  const DAILY_EVERY = 10;
  /* The newest resolved incidents that are loaded. The server says when more exist. */
  const CLOSED_LIMIT = 100;
  /* The server lists at most this many stored delivery attempts. */
  const ATTEMPT_LIMIT = 40;
  const SETTINGS_SECTIONS = ["services", "alerts", "credentials", "installation", "history"];

  /* Every read the console depends on. Each keeps its own evidence, so one
     failed request marks one source and leaves the others as they are. */
  const SOURCES = {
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

  function freshEvidence() {
    const evidence = {};
    for (const name of Object.keys(SOURCES)) evidence[name] = L.emptyEvidence();
    return evidence;
  }

  function freshManage() {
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

  const state = {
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

  const INCIDENT_QUICK_FILTERS = [
    ["all", "All open"],
    ["critical", "Critical"],
    ["unacked", "Unacknowledged"],
    ["silenced", "Silenced"],
  ];

  const MONITOR_QUICK_FILTERS = [
    ["all", "All"],
    ["down", "Down"],
    ["degraded", "Degraded"],
    ["stale", "Stale"],
    ["security", "Security gap"],
    ["maintenance", "Maintenance"],
    ["paused", "Paused"],
  ];

  const DASHBOARD_TABS = [
    ["overview", "Overview"],
    ["monitors", "Monitors"],
    ["incidents", "Incidents"],
    ["security", "Security"],
    ["notifications", "Notifications"],
    ["system", "System"],
    ["settings", "Settings"],
  ];

  function currentRoute() {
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
          : SETTINGS_SECTIONS.indexOf(parts[1]) >= 0
            ? parts[1]
            : "services",
      state: params.get("state") || "",
      q: params.get("q") || "",
      project: params.get("project") || "",
    };
  }

  function syncRoute() {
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

  function focusMonitorRow(monitorId) {
    globalThis.requestAnimationFrame(() => {
      const control = app.querySelector('[data-key="toggle:' + monitorId + '"]');
      if (control) control.scrollIntoView({ block: "nearest" });
    });
  }

  /* The address of the monitor list with the filters that are set. */
  function monitorsHash(change) {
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

  function navigate(tab, monitorId, filter) {
    let suffix = monitorId ? "/" + encodeURIComponent(monitorId) : "";
    if (!monitorId && filter && filter !== "all") suffix += "?state=" + filter;
    location.hash = tab + suffix;
    syncRoute();
    state.focusHeading = true;
    render();
    if (monitorId) focusMonitorRow(monitorId);
  }

  function askConfirm(title, body, label, action) {
    const active = document.activeElement;
    if (active && app.contains(active)) {
      if (!active.dataset.key) active.setAttribute("data-key", "confirm-return");
      state.confirmReturn = active.dataset.key || "confirm-return";
    }
    state.confirm = { title: title, body: body, label: label, action: action };
    render();
  }

  function storedToken() {
    try {
      return sessionStorage.getItem(TOKEN_KEY) || "";
    } catch {
      return "";
    }
  }

  function storeToken(token) {
    try {
      if (token) sessionStorage.setItem(TOKEN_KEY, token);
      else sessionStorage.removeItem(TOKEN_KEY);
    } catch {
      /* Storage is unavailable. The token then lasts until the page reloads. */
    }
  }

  async function api(path, options) {
    const request = options || {};
    const headers = { authorization: "Bearer " + state.token };
    let body;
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
    /* A refusal from a runtime may be plain text. Its status says enough. */
    const data = await response.json().catch(() => null);
    return { status: response.status, ok: response.ok, data: data || {} };
  }

  function signOut(reason) {
    storeToken("");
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

  function mark(name, ok) {
    state.evidence[name] = L.applyEvidence(state.evidence[name], { ok: ok }, Date.now());
    return ok;
  }

  /* Reads one source. A request that cannot be made is a failed read of
     that source, not a failure of the whole refresh. */
  async function read(name, path, keep) {
    let result;
    try {
      result = await api(path);
    } catch {
      result = { ok: false, status: 0, data: {} };
    }
    if (mark(name, result.ok)) keep(result.data);
    return result;
  }

  /* Nothing was read in this cycle, so nothing that is held is current. */
  function markAllFailed() {
    for (const name of Object.keys(SOURCES)) {
      if (state.evidence[name].tried || name === "overview") mark(name, false);
    }
    for (const id of Object.keys(state.readiness)) {
      const slot = state.readiness[id];
      slot.evidence = L.applyEvidence(slot.evidence, { ok: false }, Date.now());
    }
  }

  async function refresh(withDaily) {
    if (!state.token || state.busy) return;
    state.busy = true;
    if (withDaily) render();
    try {
      const wantDaily = withDaily || state.refreshes % DAILY_EVERY === 0;
      const overview = await api("/v1/monitors" + (wantDaily ? "?days=90" : ""));
      if (overview.status === 401) {
        signOut("That token was not accepted. Paste OPERATOR_TOKEN or STATUS_READ_TOKEN again.");
        return;
      }
      if (overview.status === 503 && overview.data.error === "not_configured") {
        signOut("No operator or read token is configured on this server.");
        return;
      }
      if (!overview.ok) {
        if (!state.overview) bootFailed("The server answered " + overview.status + ".");
        else markAllFailed();
        return;
      }
      state.bootError = "";
      mark("overview", true);
      state.refreshes += 1;
      state.overview = overview.data;
      if (wantDaily) {
        state.firstDay = overview.data.firstDay;
        state.daily = {};
        for (const monitor of overview.data.monitors) {
          state.daily[monitor.id] = { uptime: monitor.uptime, days: monitor.dailyUptime };
        }
      }
      if (!state.test.projectId && overview.data.projects.length > 0) {
        state.test.projectId = overview.data.projects[0].id;
      }
      /* The read token cannot ask for the rest. */
      state.operator = overview.data.operator === true;
      if (state.operator) {
        await Promise.all([
          read("incidents", "/v1/incidents?status=open&limit=100", (data) => {
            state.openIncidents = data.incidents || [];
            state.openTruncated = data.truncated === true;
          }),
          read("closed", "/v1/incidents?status=closed&limit=" + CLOSED_LIMIT, (data) => {
            state.closedIncidents = data.incidents || [];
            /* An older server does not say. A full page is then taken as cut. */
            state.closedTruncated =
              typeof data.truncated === "boolean"
                ? data.truncated
                : state.closedIncidents.length >= CLOSED_LIMIT;
          }),
          read("failed", "/v1/outbox/failed", (data) => {
            state.failed = data.alerts || [];
            state.failedCounts = { active: data.active || 0, dismissed: data.dismissed || 0 };
          }),
          read("dismissed", "/v1/outbox/failed?dismissed=true", (data) => {
            state.dismissed = data.alerts || [];
          }),
          read("deliveries", "/v1/outbox/evidence", (data) => {
            state.deliveries = data.deliveries || [];
          }),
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

  async function loadDetail(id, before) {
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
      const historyPath =
        "/v1/monitors/" +
        encodeURIComponent(id) +
        "/history?limit=20" +
        (before ? "&before=" + before : "");
      const [uptime, history] = await Promise.all([
        older ? { ok: true, data: {} } : api("/v1/monitors/" + encodeURIComponent(id) + "/uptime"),
        api(historyPath),
      ]);
      if (uptime.ok && history.ok) {
        const previous = state.detail[id] || {};
        state.detail[id] = {
          windows: older ? previous.windows : uptime.data.windows || {},
          checks: older
            ? (previous.checks || []).concat(history.data.checks || [])
            : history.data.checks || [],
          days: older ? previous.days : uptime.data.days || [],
          nextBefore: history.data.nextBefore || null,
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
  async function loadSystem(quiet) {
    if (!state.token || !state.operator || state.systemLoading) return;
    state.systemLoading = true;
    await Promise.all([
      read("transports", "/v1/status/transports", (data) => {
        state.system.transports = data;
      }),
      read("diagnostics", "/v1/diagnostics/monitors", (data) => {
        state.system.diagnostics = data;
      }),
    ]);
    state.systemLoading = false;
    if (!quiet) render();
  }

  function toggle(id) {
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

  function projectName(id) {
    const project = ((state.overview && state.overview.projects) || []).find(
      (item) => item.id === id,
    );
    return project ? project.name : id || "";
  }

  function monitorById(id) {
    return ((state.overview && state.overview.monitors) || []).find((item) => item.id === id);
  }

  /* A test alert is stored under `test-` and its project id. */
  function monitorName(id) {
    const overview = state.overview || { monitors: [], projects: [] };
    const monitor = monitorById(id);
    if (monitor) return monitor.name;
    const project = overview.projects.find((item) => "test-" + item.id === id);
    return project ? "Test alert for " + project.name : id;
  }

  async function act(label, done, path, body) {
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
          const id = path.split("/").slice(-2)[0];
          state.undoIds = [decodeURIComponent(id)];
        }
      } else {
        state.message = ["bad", label + " failed: ", result.data.error || "HTTP " + result.status];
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

  function testOutcome(id, delivery) {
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
      return [
        "warn",
        "Test alert " + id + " is waiting to be sent. Its state is " + delivery + ".",
      ];
    }
    return ["warn", "Test alert " + id + " was stored. Its delivery state could not be read."];
  }

  async function sendTest() {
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
          "The test alert was refused: " + explain(result.data.error || "HTTP " + result.status),
        ];
      }
    } catch {
      state.test.result = ["bad", "The server could not be reached. No test alert was sent."];
    }
    state.test.sending = false;
    await refresh(false);
    render();
  }

  /* ---------------------------------------------------------------- */
  /* Shared pieces                                                     */
  /* ---------------------------------------------------------------- */

  function pill(kind, text, title) {
    return el("span", { class: "pill " + (kind || ""), text: text, title: title || null });
  }

  function status(kind, text, title) {
    return el("span", { class: "status " + (kind || ""), text: text, title: title || null });
  }

  function severityPill(incident) {
    const word = incident.severity || "incident";
    return pill(SEVERITY[incident.severity] || "", word.charAt(0).toUpperCase() + word.slice(1));
  }

  function glyph(kind) {
    return icon(
      kind === "ok" ? "check" : kind === "bad" || kind === "warn" ? "alert" : "info",
      "glyph",
    );
  }

  /* A moment as local time. The exact UTC time is in the tooltip. */
  function stamp(at) {
    if (typeof at !== "number") return "\u2014";
    const iso = new Date(at).toISOString();
    return el("time", {
      datetime: iso,
      title: iso.replace("T", " ").slice(0, 19) + " UTC",
      text: clock(at),
    });
  }

  /* A moment as an age, for a value that is read again on every refresh. */
  function since(at, now) {
    if (typeof at !== "number") return "never";
    return el("time", {
      datetime: new Date(at).toISOString(),
      title: clock(at),
      text: ago(at, now),
    });
  }

  function banner(kind, text) {
    return el(
      "div",
      { class: "banner " + kind, role: "status" },
      glyph(kind),
      el("span", { text }),
    );
  }

  function card(title, head, ...children) {
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: title }), head),
      children,
    );
  }

  function fact(label, value) {
    return el("div", { class: "fact" }, el("dt", { text: label }), el("dd", {}, value));
  }

  function textLink(text, onclick, key) {
    return el("button", {
      type: "button",
      class: "text-link",
      "data-key": key || null,
      text,
      onclick,
    });
  }

  /* Filter buttons. An option is [id, label, count]. A count of zero is dimmed. */
  function chips(label, prefix, options, active, pick) {
    return el(
      "div",
      { class: "chip-row", role: "group", "aria-label": label },
      options.map(([id, text, count]) =>
        el(
          "button",
          {
            type: "button",
            class: "chip" + (count === 0 && active !== id ? " none" : ""),
            "aria-pressed": active === id ? "true" : "false",
            "data-key": prefix + id,
            onclick: () => pick(id),
          },
          text,
          typeof count === "number" ? el("span", { class: "count", text: String(count) }) : null,
        ),
      ),
    );
  }

  /* One cell of a summary strip. `cell` comes from the evidence model. */
  function kpi(label, cell, note, go) {
    const tone = !cell.known ? "unknown" : cell.kind || "quiet";
    const body = [
      el("span", { class: "label", text: label }),
      " ",
      el("span", { class: "value", text: cell.value }),
      " ",
      el("span", { class: "note", text: cell.note || note || "" }),
    ];
    return go
      ? el(
          "button",
          { type: "button", class: "kpi " + tone, "data-key": "kpi:" + label, onclick: go },
          body,
        )
      : el("div", { class: "kpi " + tone }, body);
  }

  /* The width a card has for a drawing, from the layout rules of the shell.
     A chart drawn at this width is shown at its own size, so its text is
     never scaled down with the window. */
  function contentWidth() {
    const full = document.documentElement.clientWidth;
    const side = full > 860 ? (state.collapsed ? 56 : 220) : 0;
    const gutter = full > 1280 ? 24 : full > 860 ? 20 : 16;
    return Math.max(280, Math.min(1680, full - side) - 2 * gutter);
  }

  function ev(name) {
    return L.evidenceState(state.evidence[name]);
  }

  function incidentModel() {
    return L.incidentSummary(
      state.evidence.incidents,
      state.openIncidents,
      Date.now(),
      state.openTruncated,
    );
  }

  function deliveryModel() {
    return L.deliveryPosture(
      {
        attempts: state.evidence.deliveries,
        failures: state.evidence.failed,
        rows: state.deliveries,
        failed: state.failed,
        failedCounts: state.failedCounts,
        limit: ATTEMPT_LIMIT,
      },
      Date.now(),
    );
  }

  /* A service can be up while its advisory feed is old. That is not a healthy shield. */
  function advisoryGap(monitor) {
    return L.coverageGap(monitor);
  }

  /* The sources one section alone reads, which that section reports at its
     top. Incident and delivery evidence is not here: the Overview banner,
     the posture rows, the navigation badges and the cards of their own
     sections already say when it is stale or was never read. */
  const SOURCE_TAB = {
    catalog: "settings",
    installation: "settings",
    transports: "system",
    diagnostics: "system",
  };

  /* A server without its catalog seal key refuses every settings route by
     name. That is how the installation is set up, not a refresh that failed. */
  function sealMissing() {
    return (
      state.manage.error === "seal_unconfigured" || state.installationError === "seal_unconfigured"
    );
  }

  /* Names every source whose latest read did not succeed. */
  function evidenceNotice() {
    if (!state.overview) return null;
    const now = Date.now();
    if (ev("overview") !== "current") {
      return notice(
        "warn",
        "The latest refresh failed. The last successful observation, from " +
          ago(state.evidence.overview.observedAt, now) +
          ", is shown. It is not a current all-clear.",
      );
    }
    if (!state.operator) return null;
    const lost = [];
    const unsealed = sealMissing();
    for (const name of Object.keys(SOURCE_TAB)) {
      if (SOURCE_TAB[name] !== state.tab) continue;
      if (unsealed && SOURCE_TAB[name] === "settings") continue;
      const read = ev(name);
      if (read === "stale") {
        lost.push(
          SOURCES[name] + " (last known " + ago(state.evidence[name].observedAt, now) + ")",
        );
      } else if (read === "unavailable") lost.push(SOURCES[name] + " (never read)");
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

  function themeButton() {
    return el(
      "div",
      { class: "theme-switch", role: "group", "aria-label": "Theme" },
      ["system", "light", "dark"].map((value) =>
        el("button", {
          type: "button",
          class: "seg",
          "data-key": "theme:" + value,
          "aria-pressed": state.theme === value ? "true" : "false",
          text: value === "system" ? "System" : value === "light" ? "Light" : "Dark",
          onclick: () => {
            state.theme = value;
            applyTheme(value);
            render();
          },
        }),
      ),
    );
  }

  function signInView() {
    return el(
      "div",
      { class: "signin-shell" },
      el(
        "section",
        { class: "card signin" },
        el(
          "div",
          { class: "body" },
          el("a", { href: "/dashboard", "aria-label": "Watchdog by NostrMash" }, brand("lockup")),
          el("h1", { text: "Operator console" }),
          state.signInError ? notice("bad", state.signInError) : null,
          el(
            "form",
            {
              onsubmit: (event) => {
                event.preventDefault();
                const token = event.target.querySelector("input").value.trim();
                /* A header value cannot carry anything else. */
                if (!/^[\x21-\x7e]+$/.test(token)) {
                  state.signInError = "A token has no spaces and only ASCII characters.";
                  render();
                  return;
                }
                state.token = token;
                state.signInError = "";
                state.signingIn = true;
                storeToken(token);
                refresh(true);
              },
            },
            el(
              "label",
              { class: "field" },
              "Operator token or read token",
              el("input", {
                type: state.tokenVisible ? "text" : "password",
                name: "token",
                autocomplete: "current-password",
                required: true,
                spellcheck: "false",
              }),
            ),
            el(
              "div",
              { class: "row" },
              el("button", {
                type: "button",
                class: "quiet",
                text: state.tokenVisible ? "Hide token" : "Show token",
                onclick: () => {
                  state.tokenVisible = !state.tokenVisible;
                  render();
                },
              }),
              el("span", { class: "grow" }),
              themeButton(),
            ),
            el("button", {
              class: "primary",
              type: "submit",
              disabled: state.signingIn,
              text: state.signingIn ? "Signing in\u2026" : "Sign in",
            }),
            el("p", {
              class: "small muted",
              text: "Paste OPERATOR_TOKEN, or STATUS_READ_TOKEN for a read-only view. It stays in this tab until you sign out or close it, and is sent only to this server.",
            }),
            state.publicStatus
              ? el(
                  "p",
                  { class: "small" },
                  el("a", { href: "/status", text: "Public status page" }),
                )
              : null,
          ),
        ),
      ),
    );
  }

  function runningOf(monitors) {
    return monitors.filter((monitor) => monitor.enabled && !monitor.maintenance);
  }

  function revisionDrift(scheduler) {
    return (
      typeof scheduler.catalogRevision === "number" &&
      typeof scheduler.headRevision === "number" &&
      scheduler.catalogRevision !== scheduler.headRevision
    );
  }

  /* The one sentence at the top of the overview. The first thing that is
     wrong, or not known, decides it. */
  function operatorHealth(overview, monitors) {
    const now = Date.now();
    const running = runningOf(monitors);
    const down = running.filter((monitor) => monitor.status === "down").length;
    const stale = running.filter((monitor) => monitor.stale).length;
    const unsettled = running.filter(
      (monitor) =>
        monitor.status === "unknown" ||
        monitor.status === "misconfigured" ||
        monitor.status === "degraded",
    ).length;
    const scheduler = overview.scheduler || {};
    const incidents = incidentModel();
    const delivery = deliveryModel();
    if (ev("overview") !== "current") {
      return {
        kind: "warn",
        text:
          "Monitor evidence is not current. The last successful observation, from " +
          ago(state.evidence.overview.observedAt, now) +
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
    if (unsettled > 0) {
      return {
        kind: "warn",
        text:
          countPhrase(unsettled, "monitor is", "monitors are") +
          " degraded, misconfigured, or unknown.",
      };
    }
    if (stale > 0) {
      return {
        kind: "warn",
        text:
          countPhrase(stale, "monitor lacks", "monitors lack") +
          " a recent check inside its window.",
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

  function operatorBanner(overview, monitors) {
    const health = operatorHealth(overview, monitors);
    return banner(health.kind, health.text);
  }

  function navAttention(tabId) {
    if (!state.operator) return null;
    if (tabId === "incidents") return incidentModel().badge;
    if (tabId === "notifications") return deliveryModel().badge;
    return null;
  }

  function navLinks(tab) {
    return DASHBOARD_TABS.filter(
      ([id]) => state.operator || id === "overview" || id === "monitors",
    ).map(([id, label]) => {
      const badge = navAttention(id);
      return el(
        "a",
        {
          href: "#" + id,
          class: id === tab ? "active" : "",
          "aria-current": id === tab ? "page" : null,
          title: state.collapsed ? label : null,
          onclick: (event) => {
            event.preventDefault();
            navigate(id);
          },
        },
        icon(id),
        el("span", { class: "nav-label", text: label }),
        /* The badge is for the eye. The same fact is spelled out for a screen reader. */
        badge
          ? el("span", {
              class: "nav-badge " + badge.kind,
              "aria-hidden": "true",
              text: badge.text,
            })
          : null,
        badge ? el("span", { class: "sr", text: ", " + badge.label }) : null,
      );
    });
  }

  function navBar() {
    const { tab } = currentRoute();
    return el("nav", { class: "nav", "aria-label": "Sections" }, navLinks(tab));
  }

  function mobileNav() {
    const { tab } = currentRoute();
    return el("nav", { class: "mobile-nav", "aria-label": "Sections" }, navLinks(tab));
  }

  /* ---------------------------------------------------------------- */
  /* Overview                                                          */
  /* ---------------------------------------------------------------- */

  function monitorRank(monitor) {
    if (monitor.maintenance) return 5;
    if (monitor.status === "disabled" || monitor.enabled === false) return 6;
    if (monitor.status === "down") return 0;
    if (monitor.status === "degraded" || monitor.status === "misconfigured" || advisoryGap(monitor))
      return 1;
    if (monitor.stale) return 2;
    if (monitor.status === "unknown") return 3;
    return 4;
  }

  function byRank(left, right) {
    return (
      monitorRank(left) - monitorRank(right) ||
      left.name.localeCompare(right.name, undefined, { numeric: true, sensitivity: "base" })
    );
  }

  function overviewMetrics(overview, monitors) {
    const now = Date.now();
    const source = state.evidence.overview;
    const running = runningOf(monitors);
    const down = running.filter((monitor) => monitor.status === "down").length;
    const degraded = running.filter(
      (monitor) => monitor.status === "degraded" || monitor.status === "misconfigured",
    ).length;
    const paused = overview.monitors.filter(
      (monitor) => !monitor.enabled || monitor.status === "disabled",
    ).length;
    const maintenance = overview.monitors.filter((monitor) => monitor.maintenance).length;
    const covered = running.filter((monitor) => monitor.security).length;
    const gaps = running.filter(advisoryGap).length;
    const incidents = incidentModel();
    const open = state.operator
      ? L.countCell(state.evidence.incidents, incidents.counts.open, now, {
          nonzero: incidents.counts.critical ? "bad" : "warn",
        })
      : { known: false, value: "\u2014", kind: "", note: "Needs the operator token" };
    return el(
      "div",
      { class: "kpis", role: "group", "aria-label": "Operational summary" },
      kpi(
        "Running",
        L.countCell(source, running.length, now, { zero: "warn", nonzero: "" }),
        "of " + overview.monitors.length + " configured",
        () => navigate("monitors"),
      ),
      kpi(
        "Down",
        L.countCell(source, down, now),
        down ? "of " + running.length + " running" : "none down",
        () => navigate("monitors", "", "down"),
      ),
      kpi(
        "Degraded",
        L.countCell(source, degraded, now, { nonzero: "warn" }),
        degraded ? "degraded or misconfigured" : "none",
        () => navigate("monitors", "", "degraded"),
      ),
      kpi(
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
      ),
      kpi(
        "Coverage gaps",
        L.countCell(source, gaps, now, { nonzero: "warn", zero: covered ? "ok" : "" }),
        covered
          ? "of " + countPhrase(covered, "covered service", "covered services")
          : "no vendor feed monitored",
        () => navigate("monitors", "", "security"),
      ),
      kpi(
        "Paused / maintenance",
        L.countCell(source, paused + maintenance, now, { nonzero: "", zero: "" }),
        paused + " paused \u00b7 " + maintenance + " in maintenance",
        () => navigate("monitors", "", paused || !maintenance ? "paused" : "maintenance"),
      ),
    );
  }

  /* Everything that needs the operator, most severe first. Each row carries
     the id of its monitor and project, so rows are told apart by identity
     and never by a display name. */
  function attentionQueue(overview, monitors) {
    const items = [];
    const now = overview.generatedAt;
    const running = runningOf(monitors);
    const add = (fields) => items.push(L.attentionItem(fields));
    const monitorItem = (monitor, fields) =>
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
    if (state.operator && state.evidence.incidents.ok) {
      const held = ev("incidents") === "current" ? "" : " Last known, not current.";
      for (const incident of state.openIncidents) {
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
          age: "open " + duration(now - incident.openedAt),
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
            (STATUS[monitor.status] || STATUS.unknown)[1] +
            (monitor.errorClass && monitor.errorClass !== monitor.status
              ? " (" + monitor.errorClass + ")"
              : "") +
            ".",
        });
      }
      if (advisoryGap(monitor)) {
        const coverage = L.coverageOf(monitor.security);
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
          age: monitor.security.succeededAt
            ? "last success " + ago(monitor.security.succeededAt, now)
            : "no success yet",
          action: () => navigate("security"),
        });
      }
    }
    const system = (key, kind, title, detail, tab, bucket) =>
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
      if (state.evidence.failed.ok) {
        for (const alert of state.failed) {
          const origin = L.deliveryOrigin(alert, overview.monitors, overview.projects);
          const monitor = monitorById(alert.monitorId);
          add({
            key: "failed:" + alert.id,
            bucket: "delivery",
            kind: "bad",
            title: origin.name,
            monitorId: origin.monitorId,
            projectId: monitor ? monitor.projectId : "",
            project: origin.project,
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
        const unlisted = L.reportedCount(state.failed.length, state.failedCounts.active);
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

  function exceptionsSection(overview, monitors) {
    const items = attentionQueue(overview, monitors);
    if (items.length === 0) return null;
    const limit = state.attentionAll ? 50 : 8;
    const shown = items.slice(0, limit);
    const severe = items.filter((item) => item.kind === "bad").length;
    return card(
      "Needs attention",
      [
        el("span", { class: "count", text: String(items.length) }),
        el("span", { class: "grow" }),
        el("span", {
          class: "small muted",
          text: severe
            ? severe + " severe \u00b7 " + (items.length - severe) + " warning"
            : "warnings only",
        }),
      ],
      el(
        "div",
        { class: "rows attention-list" },
        shown.map((item) =>
          el(
            "button",
            {
              type: "button",
              class: "row-link attention-row",
              "data-key": "attention:" + item.key,
              onclick: item.action,
            },
            pill(item.kind, L.attentionLabel(item)),
            el("span", { class: "title clip", text: item.title }),
            el("span", {
              class: "meta",
              text: (item.project ? item.project + " \u00b7 " : "") + item.detail,
            }),
            el("span", { class: "age num", text: item.age }),
            icon("chevron", "chev"),
          ),
        ),
      ),
      items.length > 8
        ? el(
            "div",
            { class: "card-foot" },
            el("span", {
              text:
                "Showing " +
                shown.length +
                " of " +
                items.length +
                ", most severe first." +
                (items.length > shown.length && state.attentionAll
                  ? " Open Monitors and Incidents for the rest."
                  : ""),
            }),
            textLink(
              state.attentionAll ? "Show fewer" : "Show " + Math.min(items.length, 50),
              () => {
                state.attentionAll = !state.attentionAll;
                render();
              },
              "attention-more",
            ),
          )
        : null,
    );
  }

  function postureSection(overview, monitors, wide) {
    const now = overview.generatedAt;
    const held = ev("overview") === "current";
    const lastKnown = "Last known " + ago(state.evidence.overview.observedAt, Date.now()) + ". ";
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
    const rows = [];
    const row = (signal, kind, label, detail, tab) =>
      rows.push({ signal, kind, label, detail, tab });
    if (!overview.monitoringEnabled)
      row("Checks", "warn", "Off", "Monitoring is off. Nothing is being checked.", "system");
    else if (!held) row("Checks", "warn", "Last known", lastKnown + cycle + ".", "system");
    else if (scheduler.state === "fresh") row("Checks", "ok", "Running", cycle + ".", "system");
    else if (scheduler.state === "stale") row("Checks", "bad", "Stale", cycle + ".", "system");
    else row("Checks", "warn", "Not started", "The scheduler has not completed a cycle.", "system");
    const infra =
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
      row(
        "Delivery evidence",
        delivery.kind,
        delivery.label,
        delivery.detail + ".",
        "notifications",
      );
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
      el(
        "div",
        { class: "rows" + (wide ? " split" : "") },
        rows.map((item) =>
          el(
            "button",
            {
              type: "button",
              class: "row-link posture-row",
              "data-key": "posture:" + item.signal,
              onclick: () => {
                if (item.tab === "settings") location.hash = "settings/alerts";
                else navigate(state.operator || item.tab === "monitors" ? item.tab : "overview");
              },
            },
            el("span", { class: "signal", text: item.signal }),
            status(item.kind, item.label),
            el("span", { class: "evidence", text: item.detail }),
          ),
        ),
      ),
    );
  }

  function estateSection(overview) {
    const held = ev("overview") === "current";
    const large = overview.monitors.length > 24;
    const groups = overview.projects
      .map((project) => ({
        project,
        rows: overview.monitors.filter((monitor) => monitor.projectId === project.id).sort(byRank),
      }))
      .filter((group) => group.rows.length > 0);
    const known = {};
    for (const project of overview.projects) known[project.id] = true;
    const orphans = overview.monitors.filter((monitor) => !known[monitor.projectId]).sort(byRank);
    if (orphans.length) groups.push({ project: { id: "", name: "No project" }, rows: orphans });
    return card(
      "Estate",
      [
        el("span", {
          class: "count",
          text:
            countPhrase(overview.monitors.length, "monitor", "monitors") +
            " \u00b7 " +
            countPhrase(groups.length, "project", "projects"),
        }),
        el("span", { class: "grow" }),
        held ? null : pill("warn", L.evidenceNote(state.evidence.overview, Date.now())),
      ],
      el(
        "div",
        { class: "estate" },
        groups.map(({ project, rows }) => {
          const shown = large ? rows.slice(0, 8) : rows;
          const trouble = rows.filter((monitor) => monitorRank(monitor) < 4).length;
          return el(
            "div",
            { class: "estate-project" },
            el(
              "header",
              {},
              el("h3", { class: "clip", text: project.name }),
              el("span", {
                class: "small muted",
                text:
                  countPhrase(rows.length, "monitor", "monitors") +
                  (trouble ? " \u00b7 " + trouble + " need review" : ""),
              }),
            ),
            el(
              "div",
              { class: "estate-head", "aria-hidden": "true" },
              el("span", { text: "Availability" }),
              el("span", { text: "Monitor" }),
              el("span", { text: "Security" }),
              el("span", { class: "right", text: "Latency" }),
            ),
            el(
              "div",
              { class: "rows" },
              shown.map((monitor) => {
                const availability = L.availabilityOf(monitor);
                const coverage = monitor.security ? L.coverageOf(monitor.security) : null;
                return el(
                  "button",
                  {
                    type: "button",
                    class: "row-link estate-row",
                    "data-key": "estate:" + monitor.id,
                    title: held ? null : "Last known, not current",
                    onclick: () => navigate("monitors", monitor.id),
                  },
                  status(held ? availability.kind : "", availability.label),
                  el("span", { class: "clip", text: monitor.name }),
                  coverage
                    ? el(
                        "span",
                        { class: "security" },
                        status(held ? coverage.kind : "", coverage.label),
                      )
                    : el("span", { class: "security muted small", text: "No feed" }),
                  el("span", { class: "telemetry right", text: latency(monitor.latencyMs) }),
                );
              }),
            ),
            shown.length < rows.length
              ? el(
                  "div",
                  { class: "estate-more" },
                  el("a", {
                    href: "#" + monitorsHash({ state: "all", project: project.id, q: "" }),
                    text: "All " + rows.length + " monitors in " + project.name,
                  }),
                  el("span", {
                    class: "muted",
                    text: " \u00b7 showing the " + shown.length + " that most need review",
                  }),
                )
              : null,
          );
        }),
      ),
    );
  }

  function recentContext() {
    if (!state.operator || !state.evidence.closed.ok) return null;
    const closed = state.closedIncidents.slice(0, 4);
    if (closed.length === 0) return null;
    const now = state.overview.generatedAt;
    return card(
      "Recent recoveries",
      [
        el("span", { class: "grow" }),
        ev("closed") === "current"
          ? null
          : pill("warn", L.evidenceNote(state.evidence.closed, Date.now())),
        textLink("All incidents", () => navigate("incidents")),
      ],
      el(
        "div",
        { class: "rows" },
        closed.map((incident) => {
          const monitor = monitorById(incident.monitorId);
          return el(
            "button",
            {
              type: "button",
              class: "row-link recovery-row",
              "data-key": "recovery:" + incident.id,
              onclick: () => navigate("incidents"),
            },
            severityPill(incident),
            el("span", { class: "clip", text: monitorName(incident.monitorId) }),
            el("span", {
              class: "muted small clip",
              text:
                (monitor ? projectName(monitor.projectId) + " \u00b7 " : "") +
                "resolved " +
                ago(incident.closedAt, now),
            }),
            el("span", {
              class: "num muted",
              text:
                typeof incident.durationMs === "number"
                  ? "lasted " + duration(incident.durationMs)
                  : "",
            }),
          );
        }),
      ),
    );
  }

  /* ---------------------------------------------------------------- */
  /* Monitors                                                          */
  /* ---------------------------------------------------------------- */

  function axisText(x, y, text, anchor) {
    return svgEl(
      "text",
      { x: String(x), y: String(y), class: "axis", "text-anchor": anchor || "start" },
      text,
    );
  }

  /* Individual check latency over the time the checks ran. The vertical
     axis starts at zero and names its unit. A check without a latency is a
     marked gap. Nothing is averaged. */
  function latencyChart(checks) {
    const model = L.latencyModel(checks);
    if (!model) return null;
    const width = 560;
    const height = 148;
    const left = 46;
    const right = 10;
    const top = 10;
    const bottom = 24;
    const plotW = width - left - right;
    const plotH = height - top - bottom;
    const px = (x) => left + x * plotW;
    const py = (y) => top + (1 - y) * plotH;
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
    const handlers = scrub(all.length, (index) => all[index].text, rest);
    const svg = svgEl(
      "svg",
      {
        class: "chart latency-chart",
        viewBox: "0 0 " + width + " " + height,
        role: "img",
        "aria-label":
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
          "Use the arrow keys to read each check. The recent checks table lists the same values.",
        ...handlers,
        ref: (node) => {
          node.__pick = (ratio) => {
            const x = (ratio * width - left) / plotW;
            let best = 0;
            for (let index = 1; index < all.length; index += 1) {
              if (Math.abs(all[index].x - x) < Math.abs(all[best].x - x)) best = index;
            }
            return best;
          };
          node.__x = (index) => px(all[index].x);
        },
      },
      model.yTicks.map((tick) =>
        svgEl("line", {
          class: "grid",
          x1: String(left),
          x2: String(width - right),
          y1: String(py(tick / model.top)),
          y2: String(py(tick / model.top)),
        }),
      ),
      model.yTicks.map((tick) =>
        axisText(
          left - 6,
          py(tick / model.top) + 4,
          tick + (tick === model.top ? " ms" : ""),
          "end",
        ),
      ),
      axisText(left, height - 6, utcTime(model.first)),
      axisText(width - right, height - 6, utcTime(model.last), "end"),
      svgEl("line", {
        class: "chart-cursor",
        x1: "-10",
        x2: "-10",
        y1: String(top),
        y2: String(top + plotH),
      }),
      model.segments.map((segment) =>
        svgEl("polyline", {
          class: "series",
          points: segment
            .map((point) => px(point.x).toFixed(1) + "," + py(point.y).toFixed(1))
            .join(" "),
        }),
      ),
      points.map((point) =>
        svgEl("circle", {
          class: "dot",
          cx: px(point.x).toFixed(1),
          cy: py(point.y).toFixed(1),
          r: "2",
        }),
      ),
      model.missing.map((gap) =>
        svgEl("path", {
          class: "gap",
          d: "M" + (px(gap.x) - 3).toFixed(1) + " " + (top + plotH - 7) + "l6 6m0-6l-6 6",
        }),
      ),
    );
    return el("div", { class: "chart-box" }, svg, el("p", { class: "chart-readout", text: rest }));
  }

  function monitorMatchesKind(monitor, kind) {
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

  function monitorMatchesText(monitor) {
    if (state.monitorProject && monitor.projectId !== state.monitorProject) return false;
    const q = state.monitorFilter.trim().toLowerCase();
    if (!q) return true;
    return (
      monitor.name.toLowerCase().includes(q) ||
      monitor.id.toLowerCase().includes(q) ||
      monitor.kind.toLowerCase().includes(q) ||
      projectName(monitor.projectId).toLowerCase().includes(q)
    );
  }

  function monitorMatches(monitor) {
    return monitorMatchesKind(monitor, state.monitorFilterKind) && monitorMatchesText(monitor);
  }

  /* The tone of a monitor state is kept only while the overview is current. */
  function availabilityStatus(monitor) {
    const availability = L.availabilityOf(monitor);
    const held = ev("overview") === "current";
    return status(
      held ? availability.kind : "",
      availability.label,
      held ? null : "Last known, not current",
    );
  }

  function coverageStatus(monitor) {
    if (!monitor.security)
      return el("span", { class: "muted", text: "\u2014", title: "No vendor feed is monitored" });
    const coverage = L.coverageOf(monitor.security);
    const held = ev("overview") === "current";
    return status(
      held ? coverage.kind : "",
      coverage.label,
      held ? coverage.detail : "Last known, not current",
    );
  }

  function recordedPercent(ratio, days) {
    const coverage = L.uptimeCoverage(days);
    if (!coverage.partial) return percent(ratio);
    return [
      percent(ratio),
      el("span", {
        class: "sub",
        text: coverage.recorded === 0 ? "no history" : "of " + coverage.recorded + " d",
        title: L.uptimeCaption(coverage),
      }),
    ];
  }

  /* The windows of one monitor, and the control that starts one. */
  function maintenanceView(monitor) {
    const id = encodeURIComponent(monitor.id);
    const windows = (state.overview.maintenanceWindows || []).filter(
      (item) => item.monitorId === monitor.id,
    );
    const lines = windows.map((item) =>
      el(
        "div",
        { class: "row" },
        el(
          "span",
          { class: "grow" },
          item.active ? "In maintenance until " : "Maintenance planned from ",
          item.active ? null : [stamp(item.startsAt), " until "],
          stamp(item.endsAt),
          item.note ? ". " + item.note : "",
          ". The monitor is not checked during a window.",
        ),
        state.operator
          ? el("button", {
              type: "button",
              "data-key": "maintenance-end:" + item.id,
              text: item.active ? "End now" : "Cancel",
              disabled: state.acting,
              onclick: () =>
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
                      "/v1/maintenance/" + encodeURIComponent(item.id) + "/end",
                    ),
                ),
            })
          : null,
      ),
    );
    if (!state.operator && lines.length === 0) return null;
    const minutes = state.maintenance[monitor.id] || MAINTENANCE_CHOICES[1][0];
    return el(
      "div",
      { class: "maintenance span" },
      el("h3", { text: "Maintenance" }),
      lines,
      state.operator
        ? el(
            "div",
            { class: "row" },
            el(
              "label",
              { class: "field" },
              "Duration",
              el(
                "select",
                {
                  "data-key": "maintenance-for:" + monitor.id,
                  onchange: (event) => {
                    state.maintenance[monitor.id] = Number(event.target.value);
                  },
                },
                MAINTENANCE_CHOICES.map(([value, label]) =>
                  el("option", { value, selected: value === minutes, text: label }),
                ),
              ),
            ),
            el(
              "label",
              { class: "field" },
              "Note (optional)",
              el("input", {
                type: "text",
                "data-key": "maintenance-note:" + monitor.id,
                value: state.maintenanceNote[monitor.id] || "",
                maxlength: "200",
                oninput: (event) => {
                  state.maintenanceNote[monitor.id] = event.target.value;
                },
              }),
            ),
            el("button", {
              type: "button",
              "data-key": "maintenance-start:" + monitor.id,
              text: "Start maintenance",
              disabled: state.acting,
              title: "The monitor is not checked until the window ends",
              onclick: () => {
                const body = {
                  minutes: state.maintenance[monitor.id] || MAINTENANCE_CHOICES[1][0],
                };
                const written = (state.maintenanceNote[monitor.id] || "").trim();
                if (written) body.note = written;
                act(
                  "Starting maintenance",
                  "Maintenance started. The monitor is not checked until it ends.",
                  "/v1/monitors/" + id + "/maintenance",
                  body,
                );
              },
            }),
          )
        : null,
    );
  }

  function historyView(monitor, now) {
    const id = monitor.id;
    const detail = state.detail[id] || { loading: true };
    if (detail.loading)
      return el("p", { class: "muted span", role: "status", text: "Loading history\u2026" });
    if (detail.error) {
      return el(
        "p",
        { class: "muted span" },
        detail.error + " ",
        textLink("Try again", () => {
          delete state.detail[id];
          loadDetail(id);
        }),
      );
    }
    const windowColumns = [
      ["Window", ""],
      ["Uptime", "num right"],
      ["Checks", "num right"],
      ["Down", "num right"],
      ["Avg latency", "num right"],
      ["History behind it", ""],
    ];
    const windows = ["24h", "7d", "30d", "90d"].map((name) => {
      const row = L.windowSummary(name, detail.windows[name], detail.days, now);
      return tableRow(windowColumns, [
        "Last " + name,
        percent(row.uptime),
        String(row.checks),
        String(row.down),
        latency(row.averageLatencyMs),
        row.partial || row.checks === 0
          ? status("warn", row.coverage, "Uptime covers only the recorded part of this window")
          : el("span", { class: "muted", text: row.coverage || "Checks recorded" }),
      ]);
    });
    const series = L.dailySeries(detail.days, now, 90);
    const checks = detail.checks.map((check) => {
      const [kind, label] = STATUS[check.status] || STATUS.unknown;
      return tableRow(CHECK_COLUMNS, [
        stamp(check.at),
        status(kind, label),
        latency(check.latencyMs),
        check.errorClass || "\u2014",
      ]);
    });
    return [
      el("div", {}, el("h3", { text: "Uptime by window" }), table(windowColumns, windows)),
      el(
        "div",
        {},
        el("h3", {
          text: "Latency of the " + detail.checks.length + " most recent checks (ms, UTC)",
        }),
        latencyChart(detail.checks) ||
          el("p", {
            class: "muted small",
            text: "Fewer than two checks have a latency, so there is nothing to chart.",
          }),
      ),
      el(
        "div",
        { class: "span" },
        el("h3", { text: "Daily uptime, last 90 days (UTC)" }),
        bars(series.firstDay, series.days, true),
      ),
      el(
        "div",
        { class: "span" },
        el("h3", { text: "Recent checks" }),
        detail.checks.length === 0
          ? el("p", { class: "muted small", text: "No checks are recorded for this monitor." })
          : table(CHECK_COLUMNS, checks),
        el(
          "div",
          { class: "row small muted card-foot" },
          el(
            "span",
            {},
            detail.stale
              ? "The latest history read failed. Showing the read from "
              : "History read ",
            since(detail.loadedAt, Date.now()),
            ".",
          ),
          detail.nextBefore
            ? textLink("Load earlier checks", () => loadDetail(id, detail.nextBefore), "more:" + id)
            : null,
        ),
      ),
    ];
  }

  function detailView(monitor, now) {
    const coverage = monitor.security ? L.coverageOf(monitor.security) : null;
    return el(
      "div",
      { class: "detail-panel" },
      el(
        "dl",
        { class: "facts span" },
        fact("Availability", availabilityStatus(monitor)),
        fact("Last check", since(monitor.lastCheckAt, now)),
        fact("Last success", since(monitor.lastSuccessAt, now)),
        fact(
          "Failures in a row",
          el("span", { class: "num", text: String(monitor.consecutiveFailures || 0) }),
        ),
        fact("Last error", el("span", { class: "mono", text: monitor.errorClass || "None" })),
        fact(
          "Security coverage",
          coverage
            ? [coverageStatus(monitor), el("div", { class: "small muted", text: coverage.detail })]
            : el("span", { class: "muted", text: "No vendor feed is monitored" }),
        ),
        fact(
          "Check",
          kindLabel(monitor.kind) + " every " + duration((monitor.intervalSeconds || 60) * 1000),
        ),
        fact("Identity", [
          el("span", { class: "mono", text: monitor.id }),
          el("div", {
            class: "small muted",
            text:
              (monitor.severity || "critical") +
              " severity" +
              (monitor.public ? " \u00b7 on the public status page" : ""),
          }),
        ]),
      ),
      historyView(monitor, now),
      maintenanceView(monitor),
    );
  }

  function monitorRows(monitor, now) {
    const daily = state.daily[monitor.id] || {};
    const uptime = daily.uptime || {};
    const open = Boolean(state.expanded[monitor.id]);
    const trouble = monitor.errorClass && monitor.status !== "healthy" ? monitor.errorClass : "";
    const rows = [
      el(
        "tr",
        { class: open ? "open" : "", "data-key": "row:" + monitor.id },
        tableRow(MONITOR_COLUMNS, [
          [
            el(
              "button",
              {
                class: "disclosure",
                type: "button",
                "data-key": "toggle:" + monitor.id,
                "aria-expanded": open ? "true" : "false",
                onclick: () => toggle(monitor.id),
              },
              icon("chevron", "chev"),
              el("span", { class: "monitor-name", text: monitor.name }),
            ),
            el("span", {
              class: "sub",
              text:
                kindLabel(monitor.kind) +
                (monitor.public ? " \u00b7 public" : "") +
                (monitor.maintenance
                  ? " \u00b7 maintenance until " + clock(monitor.maintenance.endsAt)
                  : ""),
            }),
            trouble ? el("span", { class: "sub bad mono", text: trouble }) : null,
          ],
          availabilityStatus(monitor),
          coverageStatus(monitor),
          since(monitor.lastCheckAt, now),
          latency(monitor.latencyMs),
          bars(state.firstDay, daily.days),
          recordedPercent(uptime["30d"], daily.days),
          recordedPercent(uptime["90d"], daily.days),
        ]).children,
      ),
    ];
    if (open) {
      rows.push(
        el(
          "tr",
          { class: "detail", "data-key": "detail:" + monitor.id },
          el("td", { colspan: MONITOR_COLUMNS.length }, detailView(monitor, now)),
        ),
      );
    }
    return rows;
  }

  function monitorFilterBar(overview, shown) {
    const inText = overview.monitors.filter(monitorMatchesText);
    const filtered =
      state.monitorFilterKind !== "all" || state.monitorFilter || state.monitorProject;
    return el(
      "div",
      { class: "toolbar" },
      el("input", {
        type: "search",
        "data-key": "monitor-filter",
        "aria-label": "Search monitors",
        value: state.monitorFilter,
        placeholder: "Search name, id, type or project",
        oninput: (event) => {
          state.monitorFilter = event.target.value;
          /* Typing rewrites the address in place. It does not add history. */
          globalThis.history.replaceState(null, "", "#" + monitorsHash());
          render();
        },
      }),
      overview.projects.length > 1
        ? el(
            "select",
            {
              "data-key": "monitor-project",
              "aria-label": "Project",
              onchange: (event) => {
                location.hash = monitorsHash({ project: event.target.value });
              },
            },
            [
              el("option", { value: "", selected: !state.monitorProject, text: "All projects" }),
            ].concat(
              overview.projects.map((project) =>
                el("option", {
                  value: project.id,
                  selected: project.id === state.monitorProject,
                  text: project.name,
                }),
              ),
            ),
          )
        : null,
      chips(
        "Filter monitors by state",
        "chip:",
        MONITOR_QUICK_FILTERS.map(([id, label]) => [
          id,
          label,
          inText.filter((monitor) => monitorMatchesKind(monitor, id)).length,
        ]),
        state.monitorFilterKind,
        (id) => {
          location.hash = monitorsHash({ state: id });
        },
      ),
      el("span", { class: "grow" }),
      el("span", {
        class: "small muted",
        role: "status",
        text: filtered
          ? shown + " of " + overview.monitors.length + " monitors"
          : overview.monitors.length + " monitors",
      }),
      filtered
        ? textLink(
            "Clear filters",
            () => {
              location.hash = "monitors";
            },
            "clear-filters",
          )
        : null,
    );
  }

  function monitorsCard(overview) {
    const rows = [];
    let shown = 0;
    const now = overview.generatedAt;
    const known = {};
    for (const project of overview.projects) known[project.id] = true;
    const groups = overview.projects.concat(
      overview.monitors.some((monitor) => !known[monitor.projectId])
        ? [{ id: null, name: "No project" }]
        : [],
    );
    for (const project of groups) {
      const monitors = overview.monitors
        .filter(
          (monitor) =>
            (project.id === null ? !known[monitor.projectId] : monitor.projectId === project.id) &&
            monitorMatches(monitor),
        )
        .sort(byRank);
      if (monitors.length === 0) continue;
      shown += monitors.length;
      const trouble = monitors.filter((monitor) => monitorRank(monitor) < 4).length;
      rows.push(
        el(
          "tr",
          { class: "group", "data-key": "group:" + project.id },
          el(
            "td",
            { colspan: MONITOR_COLUMNS.length },
            project.name,
            el("span", {
              class: "count",
              text:
                countPhrase(monitors.length, "monitor", "monitors") +
                (trouble ? " \u00b7 " + trouble + " need review" : ""),
            }),
          ),
        ),
      );
      for (const monitor of monitors) rows.push(...monitorRows(monitor, now));
    }
    return card(
      "Monitors",
      [
        el("span", { class: "grow" }),
        ev("overview") === "current"
          ? null
          : pill("warn", L.evidenceNote(state.evidence.overview, Date.now())),
        overview.recording ? null : pill("warn", "Check history is off", "CHECK_HISTORY=false"),
      ],
      monitorFilterBar(overview, shown),
      rows.length === 0
        ? el(
            "p",
            { class: "empty" },
            overview.monitors.length === 0
              ? "No monitor is configured yet. "
              : "No monitor matches these filters. ",
            overview.monitors.length === 0
              ? el("a", { href: "/setup", text: "Set up a project" })
              : textLink("Clear filters", () => {
                  location.hash = "monitors";
                }),
          )
        : table(MONITOR_COLUMNS, rows),
    );
  }

  /* ---------------------------------------------------------------- */
  /* Incidents                                                         */
  /* ---------------------------------------------------------------- */

  function incidentMatches(incident, now) {
    const filter = state.incidentFilter;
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

  function incidentFilterChips(now) {
    return chips(
      "Filter incidents",
      "incident-chip:",
      INCIDENT_QUICK_FILTERS.map(([id, label]) => {
        const previous = state.incidentFilter;
        state.incidentFilter = id;
        const count = state.openIncidents.filter((incident) =>
          incidentMatches(incident, now),
        ).length;
        state.incidentFilter = previous;
        return [id, label, count];
      }),
      state.incidentFilter,
      (id) => {
        state.incidentFilter = id;
        render();
      },
    );
  }

  function closedHistory() {
    return L.incidentHistory(
      state.evidence.closed,
      state.closedIncidents,
      state.closedTruncated,
      CLOSED_LIMIT,
    );
  }

  function incidentsTabIntro(now) {
    const model = incidentModel();
    const clock_ = Date.now();
    const open = (count, tone) => L.countCell(state.evidence.incidents, count, clock_, tone);
    const history = closedHistory();
    const week = now - 7 * L.DAY;
    const resolved = state.closedIncidents.filter(
      (incident) => typeof incident.closedAt === "number" && incident.closedAt >= week,
    ).length;
    const cut = history.truncated && history.completeSince > week;
    return [
      banner(model.kind, model.text),
      el(
        "div",
        { class: "kpis compact", role: "group", "aria-label": "Incident summary" },
        kpi(
          "Open",
          open(model.counts.open, { nonzero: model.counts.critical ? "bad" : "warn" }),
          model.cut ? "at least, latest loaded" : "incidents",
        ),
        kpi("Critical", open(model.counts.critical), "of the open incidents"),
        kpi(
          "Unacknowledged",
          open(model.counts.unacked, { nonzero: "warn" }),
          "reminders continue",
        ),
        kpi("Silenced", open(model.counts.silenced, { nonzero: "", zero: "" }), "reminders paused"),
        kpi(
          "Resolved, 7 days",
          L.countCell(state.evidence.closed, resolved, clock_, { nonzero: "", zero: "" }),
          cut ? "at least, older rows not loaded" : "closed in the last 7 days",
        ),
      ),
    ];
  }

  function deliveryLines(incidentId) {
    const rows = state.deliveries.filter((row) => row.incidentId === incidentId);
    if (rows.length === 0) return null;
    return el(
      "div",
      { class: "row small" },
      el("span", { class: "muted", text: "Alerts:" }),
      rows.map((row) =>
        status(
          L.deliveryKind(row.state),
          transportName(row.destination) + " \u00b7 " + L.outboxLabel(row.state),
        ),
      ),
      textLink("Delivery evidence", () => navigate("notifications")),
    );
  }

  function incidentView(incident, now) {
    const minutes = state.silence[incident.id] || SILENCE_CHOICES[0][0];
    const live = monitorById(incident.monitorId);
    const acked = typeof incident.ackedAt === "number";
    const silenced = typeof incident.silencedUntil === "number" && incident.silencedUntil > now;
    const id = encodeURIComponent(incident.id);
    return el(
      "div",
      { class: "incident", "data-key": "incident:" + incident.id },
      el(
        "div",
        { class: "incident-body" },
        el(
          "div",
          { class: "incident-head" },
          severityPill(incident),
          textLink(monitorName(incident.monitorId), () => navigate("monitors", incident.monitorId)),
          live ? el("span", { class: "muted small", text: projectName(live.projectId) }) : null,
          el("span", {
            class: "muted small",
            text:
              (incident.kind || "incident").replace(/_/g, " ") +
              " \u00b7 open " +
              duration(now - incident.openedAt),
          }),
        ),
        el("p", { class: "wrap", text: incident.openReason || incident.kind }),
        el(
          "div",
          { class: "row small" },
          status(
            acked ? "ok" : "warn",
            acked ? "Acknowledged" : "Unacknowledged",
            acked ? clock(incident.ackedAt) : null,
          ),
          silenced ? status("info", "Silenced until " + clock(incident.silencedUntil)) : null,
          live
            ? status(
                L.availabilityOf(live).kind,
                "Monitor " + L.availabilityOf(live).label.toLowerCase() + " now",
                live.status === "healthy"
                  ? "The monitor has recovered. The incident stays open until it is closed."
                  : null,
              )
            : null,
        ),
        el(
          "p",
          { class: "small muted" },
          "Opened ",
          stamp(incident.openedAt),
          incident.errorClass
            ? [" \u00b7 ", el("span", { class: "mono", text: incident.errorClass })]
            : null,
          " \u00b7 " + countPhrase(incident.reminderCount || 0, "reminder sent", "reminders sent"),
          live && live.status === "healthy"
            ? " \u00b7 The monitor has recovered. The incident stays open until it is closed."
            : "",
        ),
        deliveryLines(incident.id),
      ),
      el(
        "div",
        { class: "incident-actions" },
        el("button", {
          type: "button",
          "data-key": "ack:" + incident.id,
          text: acked ? "Acknowledged" : "Acknowledge",
          title: acked
            ? "Already acknowledged"
            : "Stops reminders. It does not close the incident or resume a monitor.",
          disabled: state.acting || acked,
          onclick: () =>
            act(
              "Acknowledge",
              "Incident acknowledged. Its reminders have stopped.",
              "/v1/incidents/" + id + "/ack",
            ),
        }),
        el(
          "select",
          {
            "aria-label": "Silence for",
            "data-key": "silence-for:" + incident.id,
            onchange: (event) => {
              state.silence[incident.id] = Number(event.target.value);
            },
          },
          SILENCE_CHOICES.map(([value, label]) =>
            el("option", { value, selected: value === minutes, text: label }),
          ),
        ),
        el("button", {
          type: "button",
          "data-key": "silence:" + incident.id,
          text: "Silence",
          title: "Pauses reminders for the chosen time",
          disabled: state.acting,
          onclick: () =>
            act(
              "Silence",
              "Incident silenced. Its reminders are paused until then.",
              "/v1/incidents/" + id + "/silence",
              { minutes: state.silence[incident.id] || SILENCE_CHOICES[0][0] },
            ),
        }),
      ),
    );
  }

  function openIncidentsCard(now) {
    const read = ev("incidents");
    const note =
      read === "current"
        ? null
        : pill("warn", L.evidenceNote(state.evidence.incidents, Date.now()));
    if (!state.evidence.incidents.ok) {
      return card(
        "Open incidents",
        [el("span", { class: "grow" }), note],
        el("p", {
          class: "empty",
          text:
            read === "loading"
              ? "Reading open incidents\u2026"
              : "Open incidents could not be read. An empty list is not proof that nothing is open.",
        }),
      );
    }
    const total = state.openIncidents.length;
    if (total === 0) {
      return card(
        "Open incidents",
        [el("span", { class: "grow" }), note],
        read === "current"
          ? el("p", { class: "empty ok" }, icon("check", "glyph"), "No incident is open.")
          : el("p", {
              class: "empty",
              text: "No incident was open at the last successful read. The latest read failed, so this is not a current all-clear.",
            }),
      );
    }
    const silent = (incident) =>
      typeof incident.silencedUntil === "number" && incident.silencedUntil > now;
    const filtered = state.openIncidents
      .filter((incident) => incidentMatches(incident, now))
      .slice()
      .sort((left, right) => {
        const rank = (incident) =>
          (incident.severity === "critical" ? 0 : 2) +
          (typeof incident.ackedAt === "number" ? 1 : 0);
        return rank(left) - rank(right) || left.openedAt - right.openedAt;
      });
    const bucket = (title, items) =>
      items.length === 0
        ? null
        : [
            el("div", { class: "group-label", text: title + " \u00b7 " + items.length }),
            items.map((incident) => incidentView(incident, now)),
          ];
    return card(
      "Open incidents",
      [
        el("span", {
          class: "count",
          text: filtered.length === total ? String(total) : filtered.length + " of " + total,
        }),
        el("span", { class: "grow" }),
        note,
      ],
      el("div", { class: "toolbar" }, incidentFilterChips(now)),
      filtered.length === 0
        ? el("p", { class: "empty", text: "No open incident matches this filter." })
        : el(
            "div",
            { class: "incident-list" },
            bucket(
              "Needs action",
              filtered.filter(
                (incident) => typeof incident.ackedAt !== "number" && !silent(incident),
              ),
            ),
            bucket(
              "Acknowledged",
              filtered.filter(
                (incident) => typeof incident.ackedAt === "number" && !silent(incident),
              ),
            ),
            bucket("Silenced", filtered.filter(silent)),
          ),
    );
  }

  function timelineCard(now) {
    const incidents = (state.evidence.incidents.ok ? state.openIncidents : []).concat(
      state.evidence.closed.ok ? state.closedIncidents : [],
    );
    const range = state.timelineRange || L.preferredTimelineRange(incidents, now);
    const history = closedHistory();
    const monitors = (state.overview && state.overview.monitors) || [];
    const model = L.timelineModel({
      incidents,
      range,
      now,
      completeSince: history.completeSince,
      extraLanes: state.timelineAll ? monitors.map((monitor) => monitor.id) : [],
      maxLanes: state.timelineAll ? 40 : 12,
    });
    const names = {};
    for (const lane of model.lanes) {
      const name = monitorName(lane.monitorId);
      names[name] = (names[name] || 0) + 1;
    }
    const laneName = (lane) => {
      const name = monitorName(lane.monitorId);
      const monitor = monitorById(lane.monitorId);
      return names[name] > 1 && monitor ? name + " \u00b7 " + projectName(monitor.projectId) : name;
    };
    const width = contentWidth() - 34;
    const label = width >= 640 ? Math.min(220, Math.round(width * 0.22)) : 0;
    const rowHeight = label ? 28 : 44;
    const axis = 22;
    const plot = width - label - 8;
    const height = model.lanes.length * rowHeight + axis;
    const px = (x) => label + x * plot;
    const fit = (text, room) => {
      const most = Math.max(8, Math.floor(room / 6.8));
      return text.length > most ? text.slice(0, most - 1) + "\u2026" : text;
    };
    const rangeWords = range === "24h" ? "24 hours" : range === "7d" ? "7 days" : "30 days";
    const marks = [];
    const hatch = "timeline-unknown";
    if (model.unknownUntil > 0 && model.lanes.length) {
      marks.push(
        svgEl(
          "defs",
          {},
          svgEl(
            "pattern",
            {
              id: hatch,
              width: "6",
              height: "6",
              patternUnits: "userSpaceOnUse",
              patternTransform: "rotate(-45)",
            },
            svgEl("rect", { width: "2", height: "6", class: "hatch" }),
          ),
        ),
        svgEl(
          "rect",
          {
            class: "unknown",
            x: String(label),
            y: "0",
            width: (model.unknownUntil * plot).toFixed(1),
            height: String(height - axis),
            fill: "url(#" + hatch + ")",
          },
          svgEl(
            "title",
            {},
            "Resolved incidents before " + L.utcDay(model.completeSince) + " are not loaded",
          ),
        ),
      );
    }
    const every = Math.ceil((model.ticks.length * 46) / Math.max(plot, 1));
    model.ticks.forEach((tick, index) => {
      marks.push(
        svgEl("line", {
          class: "tick",
          x1: px(tick.x).toFixed(1),
          x2: px(tick.x).toFixed(1),
          y1: "0",
          y2: String(height - axis + 4),
        }),
      );
      if ((model.ticks.length - 1 - index) % every === 0) {
        marks.push(
          svgEl(
            "text",
            {
              class: "axis",
              x: px(tick.x).toFixed(1),
              y: String(height - 5),
              "text-anchor": tick.x > 0.96 ? "end" : tick.x < 0.04 ? "start" : "middle",
            },
            tick.label,
          ),
        );
      }
    });
    model.lanes.forEach((lane, index) => {
      const top = index * rowHeight;
      const full = laneName(lane);
      const mid = label ? top + rowHeight / 2 : top + 31;
      marks.push(
        svgEl(
          "text",
          { class: "lane-name", x: "0", y: String(label ? top + 18 : top + 14) },
          fit(full, label ? label - 12 : width),
          svgEl("title", {}, full),
        ),
        svgEl("line", {
          class: "lane",
          x1: "0",
          x2: String(width),
          y1: String(top + rowHeight),
          y2: String(top + rowHeight),
        }),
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
            svgEl("rect", {
              class: kind,
              x: (x - 9).toFixed(1),
              y: String(mid - 7),
              width: "18",
              height: "14",
              rx: "7",
            }),
            svgEl(
              "text",
              { class: "mark-count", x: x.toFixed(1), y: String(mid + 4), "text-anchor": "middle" },
              String(mark.count),
            ),
          ];
        } else if (mark.point) {
          shape = svgEl("path", {
            class: kind,
            d: "M" + x.toFixed(1) + " " + (mid - 6) + "l6 6-6 6-6-6z",
          });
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
          shape = svgEl("path", {
            class: kind,
            d: "M" + start + "H" + px(mark.x1).toFixed(1) + "V" + (mid - 6) + "z",
          });
        }
        marks.push(svgEl("g", {}, svgEl("title", {}, summary), shape));
      }
    });
    const listed = incidents
      .filter((incident) => {
        const end = typeof incident.closedAt === "number" ? incident.closedAt : now;
        return end >= model.start && incident.openedAt <= now;
      })
      .sort((left, right) => right.openedAt - left.openedAt);
    const listColumns = [
      ["Monitor", "name"],
      ["State", ""],
      ["Opened", "num"],
      ["Ended", "num"],
      ["Lasted", "num right"],
    ];
    const partial = [];
    if (!state.evidence.closed.ok)
      partial.push("Resolved incidents could not be read, so only open incidents are drawn.");
    else if (ev("closed") === "stale")
      partial.push(
        "Resolved incidents are " +
          L.evidenceNote(state.evidence.closed, Date.now()).toLowerCase() +
          ".",
      );
    if (!state.evidence.incidents.ok)
      partial.push("Open incidents could not be read and are not drawn.");
    if (model.unknownUntil > 0) {
      partial.push(
        "Only the latest " +
          history.loaded +
          " resolved incidents are loaded. The hatched span before " +
          L.utcDay(model.completeSince) +
          " is unknown, not incident-free.",
      );
    }
    return card(
      "Incident timeline",
      [
        el("span", { class: "count", text: "last " + rangeWords + ", UTC" }),
        el("span", { class: "grow" }),
        el(
          "label",
          { class: "check small" },
          el("input", {
            type: "checkbox",
            "data-key": "timeline-all",
            checked: state.timelineAll,
            onchange: (event) => {
              state.timelineAll = event.target.checked;
              render();
            },
          }),
          "Unaffected monitors",
        ),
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
            state.timelineRange = id;
            render();
          },
        ),
      ],
      partial.length ? el("p", { class: "card-note", text: partial.join(" ") }) : null,
      model.lanes.length === 0
        ? el("p", {
            class: "empty",
            text:
              "No loaded incident falls in the last " +
              rangeWords +
              ". Monitors without an incident are not drawn unless you ask for them.",
          })
        : el(
            "div",
            { class: "timeline" },
            svgEl(
              "svg",
              {
                viewBox: "0 0 " + width + " " + height,
                role: "img",
                "aria-label":
                  model.incidents +
                  " incidents on " +
                  countPhrase(
                    model.lanes.filter((lane) => !lane.extra).length,
                    "monitor",
                    "monitors",
                  ) +
                  " over the last " +
                  rangeWords +
                  ". The list below the chart gives each one.",
              },
              marks,
            ),
            el(
              "div",
              { class: "legend" },
              el("span", { class: "key" }, el("span", { class: "swatch open" }), "Open, critical"),
              el(
                "span",
                { class: "key" },
                el("span", { class: "swatch open warning" }),
                "Open, warning",
              ),
              el("span", { class: "key" }, el("span", { class: "swatch" }), "Resolved"),
              el(
                "span",
                { class: "key" },
                el("span", { class: "swatch point" }),
                "Brief, marker not to scale",
              ),
              model.unknownUntil > 0
                ? el(
                    "span",
                    { class: "key" },
                    el("span", { class: "swatch unknown" }),
                    "Not loaded",
                  )
                : null,
              model.hiddenLanes > 0
                ? el("span", { text: model.hiddenLanes + " more monitors are not drawn." })
                : null,
            ),
          ),
      listed.length
        ? el(
            "details",
            { class: "settings-block", "data-key": "timeline-list" },
            el("summary", {
              text:
                "List " + countPhrase(listed.length, "incident", "incidents") + " in this range",
            }),
            table(
              listColumns,
              listed.slice(0, 50).map((incident) => {
                const open = typeof incident.closedAt !== "number";
                return tableRow(listColumns, [
                  monitorName(incident.monitorId),
                  status(
                    open ? SEVERITY[incident.severity] || "warn" : "",
                    open ? "Open" : "Resolved",
                  ),
                  stamp(incident.openedAt),
                  open ? "\u2014" : stamp(incident.closedAt),
                  duration((open ? now : incident.closedAt) - incident.openedAt),
                ]);
              }),
            ),
            listed.length > 50
              ? el("p", {
                  class: "card-note",
                  text: "The first 50 are listed. Resolved incidents below has the rest.",
                })
              : null,
          )
        : null,
    );
  }

  function closedIncidentsCard() {
    const read = ev("closed");
    const history = closedHistory();
    const note =
      read === "current" ? null : pill("warn", L.evidenceNote(state.evidence.closed, Date.now()));
    if (state.closedIncidents.length === 0) {
      return card(
        "Resolved incidents",
        [el("span", { class: "grow" }), note],
        el("p", {
          class: "empty",
          text: !state.evidence.closed.ok
            ? read === "loading"
              ? "Reading resolved incidents\u2026"
              : "Resolved incidents could not be read. This is not an empty history."
            : read === "current"
              ? "No resolved incident is stored in the recorded history."
              : "No resolved incident was stored at the last successful read.",
        }),
      );
    }
    const shown = state.closedIncidents.slice(0, state.closedShown);
    return card(
      "Resolved incidents",
      [
        el("span", {
          class: "count",
          text: history.truncated ? "latest " + history.loaded : String(history.loaded),
        }),
        el("span", { class: "grow" }),
        note,
      ],
      table(
        INCIDENT_COLUMNS,
        shown.map((incident) =>
          tableRow(INCIDENT_COLUMNS, [
            textLink(monitorName(incident.monitorId), () =>
              navigate("monitors", incident.monitorId),
            ),
            severityPill(incident),
            stamp(incident.openedAt),
            stamp(incident.closedAt),
            typeof incident.durationMs === "number" ? duration(incident.durationMs) : "\u2014",
            (incident.closeReason || "").replace(/_/g, " ") || "\u2014",
          ]),
        ),
      ),
      el(
        "div",
        { class: "card-foot" },
        el("span", {
          text:
            "Showing " +
            shown.length +
            " of " +
            history.loaded +
            " loaded." +
            (history.truncated ? " " + history.note : ""),
        }),
        shown.length < state.closedIncidents.length
          ? textLink(
              "Show 20 more",
              () => {
                state.closedShown += 20;
                render();
              },
              "closed-more",
            )
          : null,
      ),
    );
  }

  /* ---------------------------------------------------------------- */
  /* Notifications                                                     */
  /* ---------------------------------------------------------------- */

  const TRANSPORT_SHORT = {
    nip17: "Nostr DM",
    nostr: "Nostr",
    marmot: "Marmot group",
    telegram: "Telegram",
    webhook: "Webhook",
    email: "Email",
    secondary_webhook: "Secondary webhook",
  };

  function transportName(value) {
    return TRANSPORT_SHORT[value] || value || "destination";
  }

  const DELIVERY_COLUMNS = [
    ["", "select"],
    ["Alert", "name"],
    ["Updated", "num optional-2"],
    ["Transport", "nowrap"],
    ["Outcome", ""],
    ["Relay evidence", "optional-2"],
    ["", "actions right"],
  ];

  const DELIVERY_FILTERS = [
    ["all", "All"],
    ["problem", "Needs attention"],
    ["accepted", "Accepted by relay"],
    ["test", "Test alerts"],
    ["dismissed", "Dismissed"],
  ];

  /* Every stored attempt, and each terminal failure the attempt list no
     longer holds. A dismissed failure is listed only under Dismissed. */
  function deliveryRows() {
    const overview = state.overview;
    const failed = {};
    for (const alert of state.failed) failed[alert.id] = alert;
    const listed = {};
    const rows = [];
    const add = (row, stateName) => {
      const origin = L.deliveryOrigin(row, overview.monitors, overview.projects);
      rows.push({
        row,
        id: row.id,
        state: stateName,
        origin,
        failed: failed[row.id] || null,
        reason: row.lastError || (failed[row.id] && failed[row.id].lastError) || "",
        updatedAt: row.updatedAt || 0,
      });
    };
    if (state.evidence.deliveries.ok) {
      for (const row of state.deliveries) {
        listed[row.id] = true;
        add(row, row.state || "unknown");
      }
    }
    if (state.evidence.failed.ok) {
      for (const alert of state.failed) if (!listed[alert.id]) add(alert, "failed");
    }
    const dismissed = state.evidence.dismissed.ok
      ? state.dismissed.map((alert) => ({
          row: alert,
          id: alert.id,
          state: "dismissed",
          origin: L.deliveryOrigin(alert, overview.monitors, overview.projects),
          failed: null,
          reason: alert.lastError || "",
          updatedAt: alert.updatedAt || 0,
        }))
      : [];
    const newest = (left, right) =>
      right.updatedAt - left.updatedAt || String(left.id).localeCompare(String(right.id));
    return { rows: rows.sort(newest), dismissed: dismissed.sort(newest) };
  }

  function deliveryMatches(item, filter) {
    if (filter === "dismissed") return item.state === "dismissed";
    if (item.state === "dismissed") return false;
    if (filter === "problem") return /^(queued|retrying|failed|dead_letter)$/.test(item.state);
    if (filter === "accepted") return item.state === "relay_accepted";
    if (filter === "test") return item.origin.type === "Test alert";
    return true;
  }

  function deliveryDetail(item) {
    const row = item.row;
    const stage = L.deliveryStage(item.state, row.messageState, row.pushState);
    const raw = (value) => el("span", { class: "mono", text: value || "none" });
    return el(
      "div",
      { class: "detail-panel" },
      el(
        "dl",
        { class: "facts span" },
        fact("Alert id", raw(row.id)),
        fact("Kind", item.origin.type),
        fact(
          "Project",
          item.origin.project ||
            el("span", { class: "muted", text: "Not recorded for this alert" }),
        ),
        fact(
          "Incident",
          row.incidentId
            ? raw(row.incidentId)
            : el("span", { class: "muted", text: "None recorded" }),
        ),
        fact(
          "Attempts",
          typeof row.attemptCount === "number" ? String(row.attemptCount) : "Not recorded",
        ),
        fact("Outbox", [stage.outboxLabel, " ", raw(item.state)]),
        fact("Application message", [
          stage.messageLabel,
          " ",
          row.messageState ? raw(row.messageState) : null,
        ]),
        fact("Push trigger", [stage.pushLabel, " ", row.pushState ? raw(row.pushState) : null]),
        fact("Device delivery", stage.deviceLabel),
        item.reason ? fact("Last error", [explain(item.reason), " ", raw(item.reason)]) : null,
      ),
    );
  }

  function dismissOlder() {
    const cutoff = Date.now() - 7 * L.DAY;
    const older = state.failed.filter((alert) => (alert.updatedAt || 0) <= cutoff);
    askConfirm(
      "Dismiss old failures",
      countPhrase(older.length, "failure", "failures") +
        " older than 7 days leave the badge. They stay under Dismissed and can be restored.",
      "Dismiss old failures",
      async () => {
        const ids = older.map((alert) => alert.id);
        const done = await act("Dismiss", "Old failures dismissed.", "/v1/outbox/failed/dismiss", {
          olderThanDays: 7,
        });
        if (done) state.undoIds = ids;
      },
    );
  }

  function dismissSelected(ids) {
    askConfirm(
      "Dismiss selected failures",
      countPhrase(ids.length, "selected failure leaves", "selected failures leave") +
        " the badge. They stay under Dismissed and can be restored.",
      "Dismiss selected",
      async () => {
        for (const id of ids) {
          await act(
            "Dismiss",
            "Selected failures dismissed.",
            "/v1/outbox/" + encodeURIComponent(id) + "/ack",
          );
        }
        state.undoIds = ids;
        state.dismissPick = {};
      },
    );
  }

  function deliverySummary(all) {
    const now = Date.now();
    const posture = deliveryModel();
    const attempts = state.evidence.deliveries;
    const accepted = state.deliveries.filter((row) => row.state === "relay_accepted").length;
    return el(
      "div",
      { class: "kpis compact", role: "group", "aria-label": "Delivery summary" },
      kpi(
        "Queued or retrying",
        L.countCell(attempts, posture.active, now, { nonzero: "warn" }),
        posture.capped
          ? "in the latest " + state.deliveries.length + " attempts"
          : "in the outbox now",
      ),
      kpi(
        "Terminal failures",
        L.countCell(state.evidence.failed, posture.failed, now),
        "not dismissed",
      ),
      kpi(
        "Accepted by relay",
        L.countCell(attempts, accepted, now, { nonzero: "", zero: "" }),
        "of " + countPhrase(state.deliveries.length, "stored attempt", "stored attempts"),
      ),
      kpi(
        "Dismissed",
        L.countCell(
          state.evidence.failed,
          L.reportedCount(all.dismissed.length, state.failedCounts.dismissed).total,
          now,
          { nonzero: "", zero: "" },
        ),
        "kept 30 days, restorable",
      ),
      kpi(
        "Device delivery",
        { known: false, value: "\u2014", kind: "", note: "Not observable" },
        "",
      ),
    );
  }

  function deliveryCard() {
    const all = deliveryRows();
    const filter = state.deliveryFilter;
    const pool = filter === "dismissed" ? all.dismissed : all.rows;
    const shown = pool.filter((item) => deliveryMatches(item, filter));
    const count = (id) =>
      (id === "dismissed" ? all.dismissed : all.rows).filter((item) => deliveryMatches(item, id))
        .length;
    const selectable = shown.filter((item) => item.failed);
    const picked = selectable.filter((item) => state.dismissPick[item.id]).map((item) => item.id);
    const cutoff = Date.now() - 7 * L.DAY;
    const old = state.failed.filter((alert) => (alert.updatedAt || 0) <= cutoff).length;
    const now = Date.now();
    const notes = [];
    for (const [name, label] of [
      ["deliveries", "Attempt history"],
      ["failed", "Failure totals"],
      ["dismissed", "Dismissed failures"],
    ]) {
      const read = ev(name);
      if (read !== "current")
        notes.push(label + ": " + L.evidenceNote(state.evidence[name], now).toLowerCase());
    }
    const nothingRead = !state.evidence.deliveries.ok && !state.evidence.failed.ok;
    const unlisted = L.reportedCount(state.failed.length, state.failedCounts.active);
    const rows = [];
    for (const item of shown) {
      const row = item.row;
      const open = Boolean(state.expandedDelivery[item.id]);
      const stage = L.deliveryStage(item.state, row.messageState, row.pushState);
      const id = encodeURIComponent(item.id);
      rows.push(
        el(
          "tr",
          { class: open ? "open" : "", "data-key": "delivery:" + item.id },
          tableRow(DELIVERY_COLUMNS, [
            item.failed
              ? el("input", {
                  type: "checkbox",
                  "data-key": "pick:" + item.id,
                  "aria-label": "Select the failed alert for " + item.origin.name,
                  checked: Boolean(state.dismissPick[item.id]),
                  onchange: (event) => {
                    state.dismissPick[item.id] = event.target.checked;
                    render();
                  },
                })
              : "",
            [
              el(
                "button",
                {
                  class: "disclosure",
                  type: "button",
                  "data-key": "delivery-toggle:" + item.id,
                  "aria-expanded": open ? "true" : "false",
                  "aria-label": "Details of the alert for " + item.origin.name,
                  onclick: () => {
                    state.expandedDelivery[item.id] = !open;
                    render();
                  },
                },
                icon("chevron", "chev"),
                el("span", { text: item.origin.name }),
              ),
              el("span", {
                class: "sub",
                text:
                  (item.origin.project || "Project not recorded") + " \u00b7 " + item.origin.type,
              }),
            ],
            row.updatedAt ? stamp(row.updatedAt) : "\u2014",
            transportName(row.destination),
            [
              status(L.deliveryKind(item.state), stage.outboxLabel),
              item.reason && item.state !== "relay_accepted"
                ? el("span", { class: "sub", text: explain(item.reason) })
                : null,
            ],
            el(
              "dl",
              { class: "stages" },
              el("dt", { text: "Message" }),
              el("dd", { text: stage.messageLabel }),
              el("dt", { text: "Push" }),
              el("dd", { text: stage.pushLabel }),
            ),
            item.state === "dismissed"
              ? el("button", {
                  type: "button",
                  "data-key": "restore:" + item.id,
                  text: "Restore",
                  disabled: state.acting,
                  onclick: () =>
                    act(
                      "Restore",
                      "The failure is back in Needs attention.",
                      "/v1/outbox/" + id + "/restore",
                    ),
                })
              : item.failed
                ? [
                    el("button", {
                      type: "button",
                      "data-key": "retry:" + item.id,
                      text: "Retry",
                      disabled: state.acting,
                      onclick: () =>
                        act(
                          "Retry",
                          "Alert queued again. It returns to this list if delivery fails again.",
                          "/v1/outbox/" + id + "/retry",
                        ),
                    }),
                    el("button", {
                      type: "button",
                      "data-key": "dismiss:" + item.id,
                      text: "Dismiss",
                      disabled: state.acting,
                      onclick: () =>
                        act(
                          "Dismiss",
                          "Dismissed. It stays under Dismissed and is removed 30 days after it failed.",
                          "/v1/outbox/" + id + "/ack",
                        ),
                    }),
                  ]
                : "",
          ]).children,
        ),
      );
      if (open) {
        rows.push(
          el(
            "tr",
            { class: "detail", "data-key": "delivery-detail:" + item.id },
            el("td", { colspan: DELIVERY_COLUMNS.length }, deliveryDetail(item)),
          ),
        );
      }
    }
    return card(
      "Delivery evidence",
      [
        el("span", {
          class: "count",
          text:
            shown.length === pool.length
              ? String(pool.length)
              : shown.length + " of " + pool.length,
        }),
        el("span", { class: "grow" }),
        notes.length ? pill("warn", notes.join(" \u00b7 ")) : null,
      ],
      el(
        "p",
        { class: "card-note" },
        "Each row is one stored outbox attempt. Relay acceptance is not phone delivery: whether a device showed the alert cannot be observed from here." +
          (state.deliveries.length >= ATTEMPT_LIMIT
            ? " The server lists the latest " +
              state.deliveries.length +
              " attempts. Older ones are not shown."
            : "") +
          (unlisted.truncated
            ? " " + unlisted.shown + " of " + unlisted.total + " terminal failures are listed."
            : ""),
      ),
      el(
        "div",
        { class: "toolbar" },
        chips(
          "Filter deliveries",
          "delivery-chip:",
          DELIVERY_FILTERS.map(([id, label]) => [id, label, count(id)]),
          filter,
          (id) => {
            state.deliveryFilter = id;
            render();
          },
        ),
      ),
      filter !== "dismissed" && state.evidence.failed.ok && state.failed.length > 0
        ? el(
            "div",
            { class: "selection-bar" },
            el("span", {
              role: "status",
              text: picked.length
                ? countPhrase(picked.length, "failure", "failures") + " selected"
                : "Select failed alerts to dismiss them together.",
            }),
            el("span", { class: "grow" }),
            selectable.length > 1
              ? el("button", {
                  type: "button",
                  class: "quiet",
                  "data-key": "pick-all",
                  text:
                    picked.length === selectable.length
                      ? "Clear selection"
                      : "Select all " + selectable.length + " failed",
                  onclick: () => {
                    const next = picked.length !== selectable.length;
                    state.dismissPick = {};
                    if (next) for (const item of selectable) state.dismissPick[item.id] = true;
                    render();
                  },
                })
              : null,
            el("button", {
              type: "button",
              "data-key": "dismiss-selected",
              text: "Dismiss selected",
              disabled: state.acting || picked.length === 0,
              title: picked.length === 0 ? "Select at least one failed alert first" : null,
              onclick: () => dismissSelected(picked),
            }),
            el("button", {
              type: "button",
              "data-key": "dismiss-old",
              text: "Dismiss older than 7 days",
              disabled: state.acting || old === 0,
              title: old === 0 ? "No failure is older than 7 days" : null,
              onclick: dismissOlder,
            }),
          )
        : null,
      rows.length === 0
        ? el("p", {
            class: "empty",
            text: nothingRead
              ? ev("deliveries") === "loading"
                ? "Reading delivery evidence\u2026"
                : "Delivery evidence could not be read. An empty list is not proof that nothing failed."
              : filter === "dismissed" && !state.evidence.dismissed.ok
                ? "Dismissed failures could not be read."
                : pool.length === 0
                  ? filter === "dismissed"
                    ? "No failure is dismissed."
                    : "No delivery attempt is stored in the outbox."
                  : "No delivery matches this filter.",
          })
        : table(DELIVERY_COLUMNS, rows),
      !state.evidence.deliveries.ok && state.evidence.failed.ok && rows.length
        ? el("p", {
            class: "card-foot",
            text: "Attempt history could not be read. Only terminal failures are listed.",
          })
        : null,
    );
  }

  function testCard(overview) {
    const choose = (key, name, options, current) =>
      el(
        "label",
        { class: "field" },
        name,
        el(
          "select",
          {
            "data-key": "test-" + key,
            onchange: (event) => {
              state.test[key === "project" ? "projectId" : "transport"] = event.target.value;
            },
          },
          options.map(([value, label]) =>
            el("option", { value, selected: value === current, text: label }),
          ),
        ),
      );
    return card(
      "Send a test alert",
      null,
      el(
        "p",
        { class: "card-note" },
        "Sends one real alert through the chosen channel. A failed test does not start ordinary checks and does not change the catalog. A project may send three an hour.",
      ),
      el(
        "form",
        {
          class: "form-panel",
          onsubmit: (event) => {
            event.preventDefault();
            sendTest();
          },
        },
        state.test.result ? notice(state.test.result[0], state.test.result[1]) : null,
        el(
          "div",
          { class: "form-grid" },
          choose(
            "project",
            "Project",
            overview.projects.map((item) => [item.id, item.name]),
            state.test.projectId,
          ),
          choose("transport", "Send through", TRANSPORTS, state.test.transport),
        ),
        el(
          "div",
          { class: "form-actions" },
          el("button", {
            class: "primary",
            type: "submit",
            "data-key": "test-send",
            disabled: state.test.sending || overview.projects.length === 0,
            text: "Send test alert",
          }),
          state.test.sending
            ? el("span", { class: "small muted", role: "status", text: "Sending\u2026" })
            : null,
        ),
      ),
    );
  }

  /* ---------------------------------------------------------------- */
  /* Security                                                          */
  /* ---------------------------------------------------------------- */

  function securityPanel(overview) {
    const now = overview.generatedAt;
    const held = ev("overview") === "current";
    const watched = overview.monitors.filter((monitor) => monitor.security);
    const tally = { current: 0, incomplete: 0, stale: 0, unavailable: 0, unknown: 0 };
    for (const monitor of watched) {
      const key = L.coverageOf(monitor.security).key;
      tally[key in tally ? key : "incomplete"] += 1;
    }
    const source = state.evidence.overview;
    const clock_ = Date.now();
    const cell = (count, tone) => L.countCell(source, count, clock_, tone);
    const columns = [
      ["Service", "name"],
      ["Coverage", ""],
      ["Availability", "optional-2"],
      ["Advisory feed", ""],
      ["Release feed", ""],
      ["Last complete check", "num right optional"],
    ];
    const feed = (stateName, checkedAt, stale) => [
      status(
        stale || (stateName !== "fresh" && stateName !== "cached") ? "warn" : held ? "ok" : "",
        L.feedStateLabel(stale ? "stale" : stateName),
      ),
      el("span", { class: "sub" }, "checked ", since(checkedAt, now)),
    ];
    const rank = { unavailable: 0, stale: 1, incomplete: 2, unknown: 3, current: 4 };
    const rows = [];
    const sorted = watched.slice().sort((left, right) => {
      const a = L.coverageOf(left.security).key;
      const b = L.coverageOf(right.security).key;
      return (
        (rank[a] == null ? 2 : rank[a]) - (rank[b] == null ? 2 : rank[b]) ||
        left.name.localeCompare(right.name)
      );
    });
    for (const monitor of sorted) {
      const sec = monitor.security;
      const coverage = L.coverageOf(sec);
      const open = Boolean(state.expandedSecurity[monitor.id]);
      rows.push(
        el(
          "tr",
          { class: open ? "open" : "", "data-key": "security:" + monitor.id },
          tableRow(columns, [
            [
              el(
                "button",
                {
                  class: "disclosure",
                  type: "button",
                  "data-key": "security-toggle:" + monitor.id,
                  "aria-expanded": open ? "true" : "false",
                  onclick: () => {
                    state.expandedSecurity[monitor.id] = !open;
                    render();
                  },
                },
                icon("chevron", "chev"),
                el("span", { text: monitor.name }),
              ),
              el("span", { class: "sub", text: projectName(monitor.projectId) }),
            ],
            status(held ? coverage.kind : "", coverage.label),
            availabilityStatus(monitor),
            feed(sec.advisoriesState, sec.advisoriesCheckedAt, sec.advisoriesStale),
            feed(sec.releasesState, sec.releasesCheckedAt, sec.releasesStale),
            since(sec.succeededAt, now),
          ]).children,
        ),
      );
      if (open) {
        rows.push(
          el(
            "tr",
            { class: "detail", "data-key": "security-detail:" + monitor.id },
            el(
              "td",
              { colspan: columns.length },
              el(
                "div",
                { class: "detail-panel" },
                el(
                  "dl",
                  { class: "facts span" },
                  fact("What this means", coverage.detail),
                  fact(
                    "Reported coverage",
                    el("span", { class: "mono", text: sec.coverage || "unknown" }),
                  ),
                  fact("Feed error", el("span", { class: "mono", text: sec.errorCode || "None" })),
                  fact(
                    "Known findings",
                    "Findings are sent as security alerts. This view shows coverage only.",
                  ),
                  fact(
                    "Availability",
                    textLink("Open " + monitor.name + " in Monitors", () =>
                      navigate("monitors", monitor.id),
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
      }
    }
    return [
      el(
        "div",
        { class: "kpis compact", role: "group", "aria-label": "Security coverage summary" },
        kpi(
          "Covered services",
          cell(watched.length, { nonzero: "", zero: "" }),
          "with a vendor feed",
        ),
        kpi(
          "Current",
          cell(tally.current, { nonzero: "ok", zero: watched.length ? "warn" : "" }),
          "complete and fresh",
        ),
        kpi(
          "Incomplete",
          cell(tally.incomplete, { nonzero: "warn", zero: "" }),
          "partial coverage",
        ),
        kpi(
          "Stale or unavailable",
          cell(tally.stale + tally.unavailable, { nonzero: "warn", zero: "" }),
          tally.stale + " stale \u00b7 " + tally.unavailable + " unavailable",
        ),
        kpi("Unknown", cell(tally.unknown, { nonzero: "warn", zero: "" }), "not established"),
        kpi(
          "Known findings",
          { known: false, value: "\u2014", kind: "", note: "Not listed here" },
          "",
        ),
      ),
      card(
        "Vendor security coverage",
        [
          el("span", { class: "count", text: String(watched.length) }),
          el("span", { class: "grow" }),
          held ? null : pill("warn", L.evidenceNote(source, clock_)),
        ],
        el(
          "p",
          { class: "card-note" },
          "Coverage says whether the vendor advisory and release feeds were read completely and recently. It is separate from availability: an incomplete feed is not a clean bill of health, and a feed outage does not mean the service is down. Findings arrive as security alerts and are not listed on this page.",
        ),
        rows.length === 0
          ? el("p", { class: "empty", text: "No vendor security monitor is configured." })
          : table(columns, rows),
      ),
    ];
  }

  /* ---------------------------------------------------------------- */
  /* System                                                            */
  /* ---------------------------------------------------------------- */

  const CSP_SOURCE = {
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

  function cspCard() {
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
        el("span", { class: "grow" }),
        list.length
          ? pill("warn", countPhrase(list.length, "blocked source", "blocked sources"))
          : pill("ok", "No violation in this session"),
      ],
      el(
        "p",
        { class: "card-note" },
        "This page allows only its own three scripts, by hash. Anything else is blocked and counted here by directive and category. Addresses and script text are never recorded.",
      ),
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
      edge
        ? el(
            "p",
            { class: "card-foot" },
            "The policy blocked a script that was added between this server and the browser, which is the policy working. The console is not affected. To stop the report, turn off script injection (for example bot or JavaScript detection) for this hostname at the edge. Do not relax the policy.",
          )
        : null,
    );
  }

  function transportsCard(now) {
    const read = ev("transports");
    const note =
      read === "current"
        ? null
        : pill("warn", L.evidenceNote(state.evidence.transports, Date.now()));
    const columns = [
      ["Project", "name"],
      ["Channel", ""],
      ["State", ""],
      ["Application message", ""],
      ["Push trigger", "optional-2"],
    ];
    const rows = [];
    if (state.evidence.transports.ok) {
      for (const project of L.transportProjects(state.system.transports)) {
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
                channel.reason ? el("span", { class: "sub", text: explain(channel.reason) }) : null,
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
      [el("span", { class: "grow" }), note],
      el(
        "p",
        { class: "card-note" },
        "What each channel last did. Historical relay acceptance is not current readiness, and neither is device delivery, which cannot be observed. Readiness per project is under Settings, Alerts.",
      ),
      !state.evidence.transports.ok
        ? el("p", {
            class: "empty",
            text:
              read === "loading"
                ? "Reading transport evidence\u2026"
                : "Transport evidence could not be read. This does not mean no transport is configured.",
          })
        : rows.length === 0
          ? el("p", { class: "empty", text: "No transport evidence is stored." })
          : table(columns, rows),
    );
  }

  function heartbeatsCard(overview, now) {
    const read = ev("diagnostics");
    const note =
      read === "current"
        ? null
        : pill("warn", L.evidenceNote(state.evidence.diagnostics, Date.now()));
    const configured = overview.monitors.filter((monitor) => monitor.kind === "signed_heartbeat");
    const columns = [
      ["Monitor", "name"],
      ["Freshness", ""],
      ["Last heartbeat", "num"],
      ["Progress changed", "num optional-2"],
    ];
    let body;
    if (!state.evidence.diagnostics.ok) {
      body =
        read === "loading"
          ? el("p", { class: "empty", text: "Reading heartbeat evidence\u2026" })
          : configured.length === 0
            ? el("p", {
                class: "empty",
                text: "Heartbeat evidence could not be read. No signed heartbeat monitor is in the monitor list.",
              })
            : table(
                columns,
                configured.map((monitor) =>
                  tableRow(columns, [
                    monitor.name,
                    status("warn", "Evidence unavailable", "The heartbeat diagnostics read failed"),
                    "\u2014",
                    "\u2014",
                  ]),
                ),
              );
    } else {
      const hearts = ((state.system.diagnostics && state.system.diagnostics.monitors) || []).filter(
        (monitor) => monitor.heartbeat,
      );
      body =
        hearts.length === 0
          ? el("p", { class: "empty", text: "No signed heartbeat monitor is enabled." })
          : table(
              columns,
              hearts.map((monitor) => {
                const beat = monitor.heartbeat || {};
                const fresh = L.heartbeatState(beat, now);
                return tableRow(columns, [
                  [
                    monitorName(monitor.id),
                    monitorName(monitor.id) === monitor.id
                      ? null
                      : el("span", { class: "sub mono", text: monitor.id }),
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
            );
    }
    return card("Heartbeats", [el("span", { class: "grow" }), note], body);
  }

  function systemPanel(overview) {
    const now = overview.generatedAt;
    const held = ev("overview") === "current";
    const scheduler = overview.scheduler || {};
    const columns = [
      ["Signal", ""],
      ["State", ""],
      ["Evidence", ""],
    ];
    const line = (signal, kind, label, evidence) =>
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
          el("span", { class: "grow" }),
          held ? null : pill("warn", L.evidenceNote(state.evidence.overview, Date.now())),
        ],
        table(columns, rows),
        el(
          "div",
          { class: "card-foot" },
          el("span", {}, "Monitor data generated ", stamp(now), "."),
          scheduler.error
            ? el(
                "span",
                {},
                "Last scheduler error: ",
                el("span", { class: "mono", text: scheduler.error }),
              )
            : null,
        ),
      ),
      state.operator ? transportsCard(now) : null,
      state.operator ? heartbeatsCard(overview, now) : null,
      cspCard(),
    ];
  }

  /* ---------------------------------------------------------------- */
  /* Settings: reads and writes                                        */
  /* ---------------------------------------------------------------- */

  function alertProjects() {
    const layer =
      state.manage.layer && Array.isArray(state.manage.layer.projects)
        ? state.manage.layer.projects
        : [];
    const seen = {};
    const projects = [];
    for (const project of layer) {
      seen[project.id] = true;
      projects.push(project);
    }
    const overview = (state.overview && state.overview.projects) || [];
    for (const project of overview) {
      if (!seen[project.id]) projects.push(project);
    }
    return projects;
  }

  /* The catalog, its revisions and the credential list. A failed read keeps
     what is held and marks it, so a route is never shown as absent because
     a request failed. */
  async function loadManage() {
    let catalog;
    let revisions;
    let credentials;
    try {
      [catalog, revisions, credentials] = await Promise.all([
        api("/v1/operator/catalog"),
        api("/v1/operator/revisions"),
        api("/v1/operator/credentials"),
      ]);
    } catch {
      mark("catalog", false);
      return;
    }
    if (catalog.ok) {
      /* A server that has not saved a catalog yet answers with no revision.
         That is a read that succeeded. */
      mark("catalog", true);
      state.manage.dirty = false;
      state.manage.revision =
        typeof catalog.data.revision === "number" ? catalog.data.revision : null;
      state.manage.error = "";
      state.manage.layer = null;
      if (typeof catalog.data.document === "string" && catalog.data.document) {
        try {
          state.manage.layer = JSON.parse(catalog.data.document);
        } catch {
          state.manage.layer = null;
        }
      }
    } else {
      mark("catalog", false);
      state.manage.error = (catalog.data && catalog.data.error) || "catalog_unavailable";
    }
    if (revisions.ok && Array.isArray(revisions.data.revisions)) {
      state.manage.revisions = revisions.data.revisions;
    }
    state.manage.credentialsKnown = credentials.ok && Array.isArray(credentials.data.credentials);
    if (state.manage.credentialsKnown) state.manage.credentials = credentials.data.credentials;
  }

  /* One onboarding read per project, four at a time. Each project keeps its
     own evidence, so one slow or failed project does not decide the others. */
  async function loadAlertReadiness() {
    if (!state.token || !state.operator || state.readinessLoading) return;
    const projects = alertProjects();
    if (projects.length === 0) return;
    state.readinessLoading = true;
    for (const project of projects) {
      if (!state.readiness[project.id]) {
        state.readiness[project.id] = { evidence: L.emptyEvidence(), data: null };
      }
    }
    render();
    const queue = projects.slice();
    const worker = async () => {
      while (queue.length) {
        const project = queue.shift();
        let result;
        try {
          result = await api("/v1/operator/onboarding?project=" + encodeURIComponent(project.id));
        } catch {
          result = { ok: false, data: {} };
        }
        const slot = state.readiness[project.id] || { evidence: L.emptyEvidence(), data: null };
        state.readiness[project.id] = {
          evidence: L.applyEvidence(slot.evidence, { ok: result.ok }, Date.now()),
          data: result.ok ? result.data : slot.data,
        };
        render();
      }
    };
    try {
      await Promise.all([worker(), worker(), worker(), worker()]);
    } finally {
      state.readinessLoading = false;
    }
    render();
  }

  async function loadInstallation() {
    if (!state.token || !state.operator || state.installationLoading) return;
    state.installationLoading = true;
    const result = await read("installation", "/v1/operator/settings", (data) => {
      state.installation = data;
    });
    state.installationError = result.ok ? "" : (result.data && result.data.error) || "";
    state.installationLoading = false;
    render();
  }

  async function operatorWrite(path, body) {
    const send = () =>
      api(path, {
        method: "POST",
        body: Object.assign({ expectedRevision: state.manage.revision }, body || {}),
      });
    state.manage.dirty = true;
    let result = await send();
    if (result.status === 409) {
      await loadManage();
      state.manage.dirty = true;
      result = await send();
      if (!result.ok) {
        state.manage.note =
          "The catalog changed. The current revision was loaded. " +
          ((result.data && result.data.error) || "Try the change again.");
        state.manage.noteKind = "bad";
      }
    }
    if (result.ok && result.data && typeof result.data.revision === "number") {
      state.manage.revision = result.data.revision;
    }
    return result;
  }

  async function manageChange(path, body, done, after) {
    if (state.acting) return;
    state.acting = true;
    state.manage.note = "";
    render();
    let ok = false;
    try {
      const result = await operatorWrite(path, body);
      ok = result.ok;
      if (result.status === 401) {
        state.manage.note = "That action needs the operator token.";
        state.manage.noteKind = "bad";
      } else if (result.ok) {
        state.manage.note = done;
        state.manage.noteKind = "ok";
        if (after) after(result.data || {});
      } else if (!state.manage.note) {
        state.manage.note = (result.data && result.data.error) || "The change was rejected.";
        state.manage.noteKind = "bad";
      }
    } catch {
      state.manage.note = "The server could not be reached. Nothing was changed.";
      state.manage.noteKind = "bad";
    }
    try {
      await refresh(false);
      if (path === "/v1/operator/settings") await loadInstallation();
    } finally {
      state.acting = false;
      render();
    }
    return ok;
  }

  function rosterKeys() {
    return (state.manage.draft.roster || "")
      .split(/\s+/)
      .map((item) => item.trim())
      .filter(Boolean);
  }

  function rosterNote(action, data) {
    const phase = (data && data.phase) || "";
    if (action === "prepare" && phase === "pending") {
      return "A new conversation is prepared. The current conversation stays active. Send the qualification message before commit.";
    }
    if (action === "test" && phase === "qualified") {
      return "The qualification message was sent to the new roster. The current conversation stays active.";
    }
    if (action === "commit" && phase === "committed") {
      return "The new conversation is active. The previous conversation and its messages stay. A removed account keeps messages it already decrypted.";
    }
    if (action === "cancel" && phase === "cancelled") {
      return "The transition was cancelled. The current conversation stays active.";
    }
    if (data && data.error === "recipient_device_absent") {
      return "The authority has no device package for that roster. No conversation was opened.";
    }
    return (data && data.error) || "The roster transition was refused.";
  }

  async function changeRoster(action) {
    if (state.acting) return;
    state.acting = true;
    state.manage.note = "";
    state.manage.noteKind = "bad";
    render();
    try {
      const result = await api("/v1/diagnostics/marmot/onboard", {
        method: "POST",
        body: {
          projectId: (state.manage.draft.routeProject || "").trim(),
          operationId: (state.manage.draft.rosterOperation || "").trim(),
          rosterTransition: action,
          roster: rosterKeys(),
          targetGroup: state.manage.rosterTarget || "",
        },
      });
      const data = result.data || {};
      if (result.status === 401) state.manage.note = "That action needs the operator token.";
      else {
        if (result.ok) {
          const target = data.targetGroup || data.groupIdHex || "";
          if (data.phase) state.manage.rosterPhase = data.phase;
          if (target) state.manage.rosterTarget = target;
          if (Array.isArray(data.targetRoster) && data.targetRoster.length > 0) {
            state.manage.draft.roster = data.targetRoster.join("\n");
          }
          state.manage.noteKind = "ok";
        }
        state.manage.note = rosterNote(action, data);
      }
    } catch {
      state.manage.note = "The server could not be reached. The conversation was not changed.";
    }
    state.acting = false;
    render();
  }

  function projectIds() {
    const seen = {};
    const ids = [];
    const add = (id) => {
      if (typeof id !== "string" || !id || seen[id]) return;
      seen[id] = true;
      ids.push(id);
    };
    const layer = state.manage.layer;
    if (layer && Array.isArray(layer.projects)) {
      for (const project of layer.projects) add(project && project.id);
    }
    if (state.overview && Array.isArray(state.overview.projects)) {
      for (const project of state.overview.projects) add(project && project.id);
    }
    return ids;
  }

  function manageProblem(key, raw) {
    const text = (raw || "").trim();
    if (!text) return "";
    if (key === "monitorId" && !/^[a-z][a-z0-9-]{0,63}$/.test(text)) {
      return "A monitor id starts with a letter and then uses lowercase letters, digits and hyphens.";
    }
    if (key === "monitorUrl" && text.indexOf("https:" + "//") !== 0) {
      return "The address has to use HTTPS.";
    }
    if (key === "monitorInterval") {
      const parsed = Number(text);
      if (!Number.isFinite(parsed) || parsed < 60 || parsed > 86400) {
        return "The interval is 60 to 86400 seconds.";
      }
    }
    if (key === "monitorFailure" || key === "monitorRecovery") {
      const parsed = Number(text);
      if (!Number.isFinite(parsed) || parsed < 1 || parsed > 10) {
        return "Enter a whole number from 1 to 10.";
      }
    }
    return "";
  }

  function manageNote() {
    if (!state.manage.note) return null;
    return notice(state.manage.noteKind || "warn", explainNode(state.manage.note));
  }

  async function showHistory(id) {
    const name = (id || "").trim();
    if (!name || state.acting) return;
    const history = await api("/v1/monitors/" + encodeURIComponent(name) + "/history?limit=20");
    if (history.status === 404) state.manage.archiveText = "No stored history for " + name + ".";
    else if (!history.ok) state.manage.archiveText = "History for " + name + " could not be read.";
    else {
      const checks = Array.isArray(history.data.checks) ? history.data.checks : [];
      state.manage.archiveText =
        checks.length === 0
          ? "No checks are stored for " + name + "."
          : checks
              .map(
                (check) =>
                  clock(check.at) +
                  " " +
                  (check.status || "unknown") +
                  (check.errorClass ? " (" + check.errorClass + ")" : ""),
              )
              .join(". ") + ".";
    }
    render();
  }

  function monitorPaused(id) {
    const layer = state.manage.layer || {};
    const paused = Array.isArray(layer.paused) ? layer.paused : [];
    if (paused.indexOf(id) !== -1) return true;
    const overview = (state.overview && state.overview.monitors) || [];
    const live = overview.find((monitor) => monitor.id === id);
    return live ? live.enabled === false : false;
  }

  function monitorDraftBody() {
    const draft = state.manage.draft;
    const number = (key, fallback) => {
      const parsed = Number((draft[key] || "").trim());
      return Number.isFinite(parsed) ? Math.trunc(parsed) : fallback;
    };
    return {
      id: (draft.monitorId || "").trim(),
      project: (draft.monitorProject || "").trim(),
      name: (draft.monitorName || "").trim(),
      url: (draft.monitorUrl || "").trim(),
      kind: (draft.monitorKind || "http").trim(),
      address: (draft.monitorAddress || "").trim(),
      predicate: (draft.monitorPredicate || "").trim(),
      predicateEquals: (draft.monitorEquals || "").trim(),
      bodyContains: (draft.monitorBody || "").trim(),
      expectedStatus: number("monitorStatus", 200),
      maxLatencyMs: number("monitorLatency", 0),
      recordType: (draft.monitorRecord || "A").trim(),
      expected: (draft.monitorExpected || "").trim(),
      warnDays: number("monitorWarn", 14),
      sha256: (draft.monitorSha || "").trim(),
      secret: (draft.monitorSecret || "").trim(),
      routingProfile: (draft.monitorProfile || "").trim(),
      hubName: (draft.monitorHub || "").trim(),
      hubRegion: (draft.monitorRegion || "").trim(),
      intervalSeconds: number("monitorInterval", 60),
      failureThreshold: number("monitorFailure", 2),
      recoveryThreshold: number("monitorRecovery", 2),
      thresholdsSet: true,
      severity: (draft.monitorSeverity || "critical").trim(),
      public: draft.monitorPublic === "yes",
    };
  }

  function manageField(key, label, options) {
    const more = options || {};
    const problem = state.manage.fieldErrors[key] || "";
    const id = "manage-" + key;
    return el(
      "label",
      { class: "field" + (more.wide ? " wide-field" : ""), for: id },
      label,
      el("input", {
        id: id,
        "data-key": "manage:" + key,
        type: more.type || "text",
        autocomplete: more.type === "password" ? "new-password" : "off",
        spellcheck: "false",
        inputmode: more.numeric ? "numeric" : null,
        disabled: more.disabled || null,
        value: state.manage.draft[key] || "",
        "aria-invalid": problem ? "true" : null,
        "aria-describedby": problem ? id + "-error" : more.hint ? id + "-hint" : null,
        oninput: (event) => {
          state.manage.draft[key] = event.target.value;
          const previous = state.manage.fieldErrors[key] || "";
          const next = manageProblem(key, event.target.value);
          if (next) state.manage.fieldErrors[key] = next;
          else delete state.manage.fieldErrors[key];
          if (next !== previous) render();
        },
      }),
      problem
        ? el("span", { id: id + "-error", class: "field-error", role: "alert", text: problem })
        : more.hint
          ? el("span", { id: id + "-hint", class: "hint", text: more.hint })
          : null,
    );
  }

  function manageSelect(key, label, options, fallback) {
    const current = state.manage.draft[key] || fallback || "";
    const problem = state.manage.fieldErrors[key] || "";
    return el(
      "label",
      { class: "field" },
      label,
      el(
        "select",
        {
          "data-key": "manage:" + key,
          "aria-invalid": problem ? "true" : null,
          onchange: (event) => {
            state.manage.draft[key] = event.target.value;
            delete state.manage.fieldErrors[key];
            render();
          },
        },
        options.map(([value, text]) => el("option", { value, selected: value === current, text })),
      ),
      problem ? el("span", { class: "field-error", role: "alert", text: problem }) : null,
    );
  }

  function closeMonitorForm() {
    const draft = state.manage.draft;
    for (const key of Object.keys(draft)) {
      if (key.indexOf("monitor") === 0) delete draft[key];
    }
    state.manage.fieldErrors = {};
    state.manage.tried = null;
    state.settingsFormOpen = false;
  }

  function fillMonitor(monitor) {
    closeMonitorForm();
    Object.assign(state.manage.draft, {
      monitorEditing: monitor.id || "",
      monitorId: monitor.id || "",
      monitorProject: monitor.project || "",
      monitorName: monitor.name || "",
      monitorKind: monitor.kind || "http",
      monitorUrl: monitor.url || "",
      monitorAddress: monitor.address || "",
      monitorPredicate: monitor.predicate || "",
      monitorEquals: monitor.predicateEquals || "",
      monitorBody: monitor.bodyContains || "",
      monitorStatus: String(monitor.expectedStatus || 200),
      monitorLatency: String(monitor.maxLatencyMs || 0),
      monitorRecord: monitor.recordType || "A",
      monitorExpected: monitor.expected || "",
      monitorWarn: String(monitor.warnDays || 14),
      monitorSha: monitor.sha256 || "",
      monitorProfile: monitor.routingProfile || "",
      monitorHub: monitor.hubName || "",
      monitorRegion: monitor.hubRegion || "",
      monitorInterval: String(monitor.intervalSeconds || 60),
      monitorFailure: String(monitor.failureThreshold || 2),
      monitorRecovery: String(monitor.recoveryThreshold || 2),
      monitorSeverity: monitor.severity || "critical",
      monitorPublic: monitor.public ? "yes" : "",
      monitorSecret: "",
    });
    state.settingsFormOpen = true;
    state.manage.note = "";
    state.focusReturn = "manage:monitorName";
    render();
  }

  /* The fields that belong to one check type. */
  function monitorCheckFields(kind) {
    const fields = [];
    const has = (list) => list.indexOf(kind) !== -1;
    if (
      has([
        "http",
        "http_json",
        "nostr_relay",
        "blossom",
        "lightning",
        "esplora",
        "alby_hub",
        "btcpay",
      ])
    ) {
      fields.push(manageField("monitorUrl", "HTTPS URL", { wide: true }));
    }
    if (has(["tcp", "dns", "tls_expiry", "electrum"])) {
      fields.push(
        manageField("monitorAddress", kind === "dns" ? "DNS name" : "Host and port", {
          wide: true,
        }),
      );
    }
    if (kind === "http_json") {
      fields.push(manageField("monitorPredicate", "JSON field, starting with /"));
      fields.push(manageField("monitorEquals", "Expected value"));
    }
    if (kind === "http") {
      fields.push(manageField("monitorBody", "Text the body must contain", { wide: true }));
      fields.push(manageField("monitorStatus", "Expected status", { numeric: true }));
      fields.push(
        manageField("monitorLatency", "Latency limit in milliseconds", {
          numeric: true,
          hint: "0 sets no limit.",
        }),
      );
    }
    if (kind === "dns") {
      fields.push(manageField("monitorRecord", "Record type"));
      fields.push(manageField("monitorExpected", "Expected answer"));
    }
    if (kind === "tls_expiry") {
      fields.push(
        manageField("monitorWarn", "Warn this many days before expiry", { numeric: true }),
      );
    }
    if (kind === "blossom")
      fields.push(manageField("monitorSha", "Expected SHA-256 digest", { wide: true }));
    if (has(["lightning", "alby_hub", "btcpay", "http"])) {
      fields.push(
        manageField(
          "monitorSecret",
          kind === "lightning" ? "Read-only macaroon" : "API key or token",
          {
            type: "password",
            wide: true,
            hint: "Stored sealed and never shown again." + (kind === "http" ? " Optional." : ""),
          },
        ),
      );
    }
    if (kind === "alby_hub") {
      fields.push(manageField("monitorProfile", "Routing profile"));
      fields.push(manageField("monitorHub", "Hub name"));
      fields.push(manageField("monitorRegion", "Hub region"));
    }
    return fields;
  }

  async function tryMonitor() {
    if (state.manage.trying) return;
    state.manage.trying = true;
    state.manage.tried = null;
    render();
    try {
      const result = await api("/v1/operator/monitors/try", {
        method: "POST",
        body: monitorDraftBody(),
      });
      state.manage.tried = result.ok
        ? [
            result.data && result.data.status === "healthy" ? "ok" : "warn",
            "This check ran once and was not saved. Result: " +
              ((result.data && result.data.status) || "unknown") +
              ".",
          ]
        : ["bad", explain((result.data && result.data.error) || "The check was not tried.")];
    } catch {
      state.manage.tried = ["bad", "The server could not be reached. The check was not tried."];
    }
    state.manage.trying = false;
    render();
  }

  function saveMonitor(existing) {
    const draft = state.manage.draft;
    const body = monitorDraftBody();
    const errors = {};
    if (!body.id) errors.monitorId = "Enter a monitor id.";
    if (!body.name) errors.monitorName = "Enter a monitor name.";
    if (!body.project) errors.monitorProject = "Choose a project.";
    for (const key of [
      "monitorId",
      "monitorUrl",
      "monitorInterval",
      "monitorFailure",
      "monitorRecovery",
    ]) {
      const problem = manageProblem(key, draft[key] || "");
      if (problem) errors[key] = problem;
    }
    if (Object.keys(errors).length) {
      state.manage.fieldErrors = errors;
      state.manage.note = "Fix the marked fields. Nothing was saved.";
      state.manage.noteKind = "bad";
      state.focusReturn = "manage:" + Object.keys(errors)[0];
      render();
      return;
    }
    state.manage.fieldErrors = {};
    manageChange(
      existing ? "/v1/operator/monitors/edit" : "/v1/operator/monitors",
      body,
      "Monitor saved.",
      closeMonitorForm,
    );
  }

  function monitorForm(saved) {
    const draft = state.manage.draft;
    const editing = Boolean(draft.monitorEditing);
    const types = state.installation ? checkTypes(state.installation.runtime === "cloudflare") : [];
    let kind = draft.monitorKind || "http";
    if (types.length && !types.some((item) => item[0] === kind)) {
      kind = "http";
      draft.monitorKind = "http";
    }
    const ids = projectIds();
    if (draft.monitorProject && ids.indexOf(draft.monitorProject) === -1)
      ids.push(draft.monitorProject);
    const section = (title, ...fields) =>
      el(
        "fieldset",
        { class: "form-section" },
        el("legend", { text: title }),
        el("div", { class: "form-grid" }, fields),
      );
    return card(
      editing ? "Edit " + (draft.monitorName || draft.monitorId) : "Add a monitor",
      null,
      el(
        "form",
        {
          class: "form-panel",
          "data-key": "monitor-form",
          onsubmit: (event) => {
            event.preventDefault();
            saveMonitor(
              editing || saved.some((monitor) => monitor.id === (draft.monitorId || "").trim()),
            );
          },
        },
        section(
          "Identity",
          manageField("monitorName", "Monitor name"),
          manageField("monitorId", "Monitor id", {
            disabled: editing,
            hint: editing
              ? "The id is the monitor's history and cannot change."
              : "Lowercase letters, digits and hyphens.",
          }),
          manageSelect(
            "monitorProject",
            "Project",
            [["", "Choose a project"]].concat(ids.map((id) => [id, projectName(id) || id])),
          ),
        ),
        el(
          "fieldset",
          { class: "form-section" },
          el("legend", { text: "Check" }),
          types.length
            ? typePicker("manage:monitorKind", kind, types, (next) => {
                draft.monitorKind = next;
                render();
              })
            : el("p", {
                class: "small muted",
                text:
                  ev("installation") === "unavailable"
                    ? "The check types this server can run could not be read."
                    : "Reading which check types this server can run.",
              }),
          el("div", { class: "form-grid" }, monitorCheckFields(kind)),
        ),
        section(
          "Schedule",
          manageField("monitorInterval", "Check interval in seconds", {
            numeric: true,
            hint: "60 to 86400.",
          }),
          manageField("monitorFailure", "Failures before an alert", {
            numeric: true,
            hint: "1 to 10.",
          }),
          manageField("monitorRecovery", "Successes before recovery", {
            numeric: true,
            hint: "1 to 10.",
          }),
        ),
        section(
          "Alerting",
          manageSelect(
            "monitorSeverity",
            "Severity",
            [
              ["critical", "Critical"],
              ["warning", "Warning"],
            ],
            "critical",
          ),
          el(
            "label",
            { class: "check" },
            el("input", {
              type: "checkbox",
              "data-key": "manage:monitorPublic",
              checked: draft.monitorPublic === "yes",
              onchange: (event) => {
                draft.monitorPublic = event.target.checked ? "yes" : "";
              },
            }),
            "Show on the public status page",
          ),
        ),
        state.manage.tried ? notice(state.manage.tried[0], state.manage.tried[1]) : null,
        el(
          "div",
          { class: "form-actions" },
          el("button", {
            type: "submit",
            class: "primary",
            "data-key": "monitor-save",
            text: "Save monitor",
            disabled: state.acting,
          }),
          el("button", {
            type: "button",
            "data-key": "monitor-try",
            text: "Try this check",
            title: "Runs the check once. Nothing is saved.",
            disabled: state.acting || state.manage.trying,
            onclick: tryMonitor,
          }),
          el("button", {
            type: "button",
            class: "quiet",
            "data-key": "monitor-cancel",
            text: "Cancel",
            onclick: () => {
              closeMonitorForm();
              state.focusReturn = "settings-form";
              render();
            },
          }),
          state.manage.trying
            ? el("span", { class: "small muted", role: "status", text: "Trying the check\u2026" })
            : null,
        ),
      ),
    );
  }

  /* The state of the catalog read, as the note a settings card shows
     instead of an empty list. */
  function catalogGate(title) {
    const read = ev("catalog");
    if (state.evidence.catalog.ok) return null;
    return card(
      title,
      null,
      el(
        "p",
        { class: "empty" },
        read === "loading"
          ? "Reading the catalog\u2026"
          : sealMissing()
            ? "Not available without the catalog seal key. Nothing here is known to be empty."
            : "The catalog could not be read" +
              (state.manage.error
                ? " (" + explain(state.manage.error).replace(/\.$/, "") + ")"
                : "") +
              ". Nothing here is known to be empty.",
      ),
    );
  }

  function catalogStale() {
    return ev("catalog") === "stale"
      ? pill("warn", L.evidenceNote(state.evidence.catalog, Date.now()))
      : null;
  }

  function servicesCard() {
    const gate = catalogGate("Services");
    if (gate) return [manageNote(), gate];
    const layer = state.manage.layer || {};
    const projects = Array.isArray(layer.projects) ? layer.projects : [];
    const monitors = Array.isArray(layer.monitors) ? layer.monitors : [];
    const overview = (state.overview && state.overview.monitors) || [];
    const draft = state.manage.draft;
    const builtIn = overview.filter((monitor) => !monitors.some((row) => row.id === monitor.id));
    const columns = [
      ["Monitor", "name"],
      ["Type", "optional-2"],
      ["Target", "optional"],
      ["Every", "num right"],
      ["State", ""],
      ["", "actions right"],
    ];
    const stateOf = (id, live) => {
      if (monitorPaused(id)) return status("plain", "Paused");
      if (!live) return status("", "Not run yet");
      const availability = L.availabilityOf(live);
      return status(availability.kind, availability.label);
    };
    const pause = (id, paused) =>
      el("button", {
        type: "button",
        "data-key": "pause:" + id,
        text: paused ? "Resume" : "Pause",
        disabled: state.acting,
        onclick: () =>
          manageChange(
            paused ? "/v1/operator/monitors/resume" : "/v1/operator/monitors/pause",
            { id },
            paused ? "Monitor resumed." : "Monitor paused.",
          ),
      });
    const rows = [];
    for (const project of projects) {
      const mine = monitors.filter((monitor) => monitor.project === project.id);
      const renaming = state.renaming === project.id;
      rows.push(
        el(
          "tr",
          { class: "group", "data-key": "project:" + project.id },
          el(
            "td",
            { colspan: columns.length },
            el(
              "div",
              { class: "row" },
              renaming
                ? [
                    el("input", {
                      type: "text",
                      "data-key": "manage:rename",
                      "aria-label": "New name for " + project.name,
                      value: draft.rename === undefined ? project.name : draft.rename,
                      oninput: (event) => {
                        draft.rename = event.target.value;
                      },
                    }),
                    el("button", {
                      type: "button",
                      "data-key": "rename-save:" + project.id,
                      text: "Save name",
                      disabled: state.acting,
                      onclick: () =>
                        manageChange(
                          "/v1/operator/projects/rename",
                          { id: project.id, name: (draft.rename || "").trim() || project.name },
                          "Project renamed.",
                          () => {
                            state.renaming = "";
                            delete draft.rename;
                          },
                        ),
                    }),
                    el("button", {
                      type: "button",
                      class: "quiet",
                      text: "Cancel",
                      onclick: () => {
                        state.renaming = "";
                        delete draft.rename;
                        render();
                      },
                    }),
                  ]
                : [
                    el("span", { text: project.name }),
                    el("span", {
                      class: "count",
                      text: countPhrase(mine.length, "monitor", "monitors"),
                    }),
                  ],
              el("span", { class: "grow" }),
              renaming
                ? null
                : [
                    el("button", {
                      type: "button",
                      class: "quiet",
                      "data-key": "rename:" + project.id,
                      text: "Rename",
                      onclick: () => {
                        state.renaming = project.id;
                        delete draft.rename;
                        state.focusReturn = "manage:rename";
                        render();
                      },
                    }),
                    el("button", {
                      type: "button",
                      class: "quiet",
                      "data-key": "remove-project:" + project.id,
                      text: "Remove project",
                      disabled: state.acting || mine.length > 0,
                      title: mine.length > 0 ? "Remove this project's monitors first" : null,
                      onclick: () =>
                        askConfirm(
                          "Remove " + project.name,
                          "The project and its notification route are removed from the catalog.",
                          "Remove project",
                          () =>
                            manageChange(
                              "/v1/operator/projects/remove",
                              { id: project.id },
                              "Project removed.",
                            ),
                        ),
                    }),
                  ],
            ),
          ),
        ),
      );
      if (mine.length === 0) {
        rows.push(
          el(
            "tr",
            { "data-key": "empty:" + project.id },
            el("td", {
              colspan: columns.length,
              class: "muted",
              text: "No monitor in this project.",
            }),
          ),
        );
      }
      for (const monitor of mine) {
        const live = overview.find((row) => row.id === monitor.id);
        const paused = monitorPaused(monitor.id);
        rows.push(
          el(
            "tr",
            {
              "data-key": "service:" + monitor.id,
              class: draft.monitorEditing === monitor.id ? "open" : "",
            },
            tableRow(columns, [
              [monitor.name, el("span", { class: "sub mono", text: monitor.id })],
              kindLabel(monitor.kind),
              el("span", { class: "mono wrap", text: monitor.url || monitor.address || "\u2014" }),
              duration((monitor.intervalSeconds || 60) * 1000),
              stateOf(monitor.id, live),
              [
                el("button", {
                  type: "button",
                  "data-key": "edit:" + monitor.id,
                  text: "Edit",
                  disabled: state.acting,
                  onclick: () => fillMonitor(monitor),
                }),
                pause(monitor.id, paused),
                el("button", {
                  type: "button",
                  class: "danger",
                  "data-key": "remove:" + monitor.id,
                  text: "Remove",
                  disabled: state.acting,
                  onclick: () =>
                    askConfirm(
                      "Remove " + monitor.name,
                      "The monitor stops running. Its stored checks stay as history under its id.",
                      "Remove",
                      () =>
                        manageChange(
                          "/v1/operator/monitors/remove",
                          { id: monitor.id },
                          "Monitor removed.",
                        ),
                    ),
                }),
              ],
            ]).children,
          ),
        );
      }
    }
    if (builtIn.length) {
      rows.push(
        el(
          "tr",
          { class: "group", "data-key": "built-in" },
          el(
            "td",
            { colspan: columns.length },
            "Built-in monitors",
            el("span", {
              class: "count",
              text: "defined by the server configuration, not editable here",
            }),
          ),
        ),
      );
      for (const monitor of builtIn) {
        rows.push(
          el(
            "tr",
            { "data-key": "service:" + monitor.id },
            tableRow(columns, [
              [monitor.name, el("span", { class: "sub mono", text: monitor.id })],
              kindLabel(monitor.kind),
              el("span", { class: "muted", text: projectName(monitor.projectId) }),
              duration((monitor.intervalSeconds || 60) * 1000),
              stateOf(monitor.id, monitor),
              pause(monitor.id, monitor.enabled === false),
            ]).children,
          ),
        );
      }
    }
    return [
      manageNote(),
      card(
        "Services",
        [
          el("span", { class: "count", text: countPhrase(overview.length, "monitor", "monitors") }),
          el("span", { class: "grow" }),
          catalogStale(),
          el("a", { href: "/setup", text: "Set up a project" }),
          el("button", {
            type: "button",
            "data-key": "settings-form",
            text: "Add a monitor",
            disabled: state.settingsFormOpen,
            onclick: () => {
              closeMonitorForm();
              state.settingsFormOpen = true;
              state.focusReturn = "manage:monitorName";
              render();
            },
          }),
        ],
        rows.length === 0
          ? el(
              "p",
              { class: "empty" },
              "No project is saved yet. ",
              el("a", { href: "/setup", text: "Set up a project" }),
            )
          : table(columns, rows),
      ),
      state.settingsFormOpen ? monitorForm(monitors) : null,
    ];
  }

  /* ---------------------------------------------------------------- */
  /* Settings: alerts                                                  */
  /* ---------------------------------------------------------------- */

  function editRoute(project, route) {
    const recipients = Array.isArray(route.emailRecipients) ? route.emailRecipients : [];
    Object.assign(state.manage.draft, {
      routeProject: project.id,
      recipient: route.recipient || "",
      group: route.conversation === "group",
      groupName: route.groupName || "",
      webhookUrl: route.webhookUrl || "",
      telegramCredential: route.telegramCredential || "",
      telegramChat: route.telegramChat || "",
      emailCredential: route.emailCredential || "",
      emailRecipients: recipients.join(", "),
      roster: "",
      rosterOperation: "",
    });
    state.manage.editingRoute = project.id;
    state.manage.rosterPhase = "";
    state.manage.rosterTarget = "";
    state.manage.fieldErrors = {};
    state.manage.note = "";
    state.focusReturn = "manage:recipient";
    render();
  }

  function routeForm(project) {
    const draft = state.manage.draft;
    const close = () => {
      state.manage.editingRoute = "";
      state.focusReturn = "route:" + project.id;
      render();
    };
    const group = (title, note, ...fields) =>
      el(
        "fieldset",
        { class: "form-section" },
        el("legend", { text: title }),
        note ? el("p", { class: "small muted", text: note }) : null,
        el("div", { class: "form-grid" }, fields),
      );
    return card(
      "Notification route for " + project.name,
      null,
      el(
        "form",
        {
          class: "form-panel",
          "data-key": "route-form",
          onsubmit: (event) => {
            event.preventDefault();
            manageChange(
              "/v1/operator/routes",
              {
                project: project.id,
                recipient: (draft.recipient || "").trim(),
                conversation: draft.group ? "group" : "direct",
                groupName: (draft.groupName || "").trim(),
                webhookUrl: (draft.webhookUrl || "").trim(),
                telegramCredential: (draft.telegramCredential || "").trim(),
                telegramChat: (draft.telegramChat || "").trim(),
                emailCredential: (draft.emailCredential || "").trim(),
                emailRecipients: (draft.emailRecipients || "")
                  .split(",")
                  .map((item) => item.trim())
                  .filter(Boolean),
              },
              "Notification route saved. Direct conversation is the default.",
              () => {
                state.manage.editingRoute = "";
              },
            );
          },
        },
        el("p", {
          class: "small muted",
          text: "The form holds the saved route. A channel left empty is saved as not configured.",
        }),
        group(
          "Nostr",
          "Required for ordinary alerts.",
          manageField("recipient", "Recipient public key", { wide: true }),
          el(
            "label",
            { class: "check" },
            el("input", {
              "data-key": "manage:group",
              type: "checkbox",
              checked: Boolean(draft.group),
              onchange: (event) => {
                draft.group = event.target.checked;
                render();
              },
            }),
            "Use a group conversation",
          ),
          draft.group ? manageField("groupName", "Group name") : null,
        ),
        group("Webhook", "Optional.", manageField("webhookUrl", "Webhook URL", { wide: true })),
        group(
          "Telegram",
          "Optional.",
          manageField("telegramCredential", "Telegram credential id"),
          manageField("telegramChat", "Telegram chat id"),
        ),
        group(
          "Email",
          "Optional.",
          manageField("emailCredential", "Email credential id"),
          manageField("emailRecipients", "Email recipients, comma separated"),
        ),
        el(
          "div",
          { class: "form-actions" },
          el("button", {
            type: "submit",
            class: "primary",
            "data-key": "route-save",
            text: "Save route",
            disabled: state.acting,
          }),
          el("button", {
            type: "button",
            class: "quiet",
            "data-key": "route-cancel",
            text: "Cancel",
            onclick: close,
          }),
        ),
      ),
      draft.group
        ? el(
            "details",
            { class: "settings-block", "data-key": "roster" },
            el("summary", { text: "Change the group roster" }),
            el(
              "div",
              { class: "form-panel" },
              el(
                "div",
                { class: "row" },
                ["pending", "qualified", "committed"].map((phase, index) =>
                  status(
                    state.manage.rosterPhase === phase ? "info" : "plain",
                    index + 1 + ". " + ["Prepare", "Qualification", "Commit"][index],
                  ),
                ),
              ),
              el("p", {
                class: "small muted",
                text: "Prepare opens a new conversation for the whole roster. The current conversation stays active until you commit. A direct conversation is refused. A removed account keeps messages it already decrypted. Saving the notification route does not change the conversation.",
              }),
              el(
                "label",
                { class: "field" },
                "Roster, one public key per line",
                el("textarea", {
                  "data-key": "manage:roster",
                  rows: "4",
                  autocomplete: "off",
                  spellcheck: "false",
                  value: draft.roster || "",
                  oninput: (event) => {
                    draft.roster = event.target.value;
                  },
                }),
              ),
              manageField("rosterOperation", "Transition id"),
              el(
                "div",
                { class: "form-actions" },
                el("button", {
                  type: "button",
                  text: "Prepare",
                  disabled: state.acting,
                  onclick: () => changeRoster("prepare"),
                }),
                el("button", {
                  type: "button",
                  text: "Send qualification",
                  disabled: state.acting,
                  onclick: () => changeRoster("test"),
                }),
                el("button", {
                  type: "button",
                  class: "danger",
                  text: "Commit",
                  disabled: state.acting,
                  onclick: () =>
                    askConfirm(
                      "Commit the roster",
                      "The new conversation becomes active. A removed account keeps messages it already decrypted.",
                      "Commit",
                      () => changeRoster("commit"),
                    ),
                }),
                el("button", {
                  type: "button",
                  class: "quiet",
                  text: "Cancel transition",
                  disabled: state.acting,
                  onclick: () => changeRoster("cancel"),
                }),
              ),
            ),
          )
        : null,
    );
  }

  function alertsCard() {
    const projects = alertProjects();
    const layer = state.manage.layer || {};
    const routes = layer.routes || {};
    const routeState = ev("catalog");
    const now = Date.now();
    const columns = [
      ["Channel", "name"],
      ["Target", "optional-2"],
      ["Readiness", ""],
      ["", "actions right"],
    ];
    const rows = [];
    let loading = 0;
    for (const project of projects) {
      const route = routes[project.id] || {};
      const slot = state.readiness[project.id] || { evidence: L.emptyEvidence(), data: null };
      const grouped = (slot.data ? slot.data.conversation : route.conversation) === "group";
      const base = {
        route,
        routeState,
        now,
        credentials: state.manage.credentials,
        credentialsKnown: state.manage.credentialsKnown,
        alertsEnabled: state.overview.alertsEnabled,
      };
      const channels = [
        [
          grouped ? "Nostr group" : "Nostr direct message",
          "Required",
          grouped ? "marmot" : "nip17",
          L.channelReadiness(
            Object.assign({}, base, {
              transport: "nostr",
              onboarding: slot.data,
              onboardingState: L.evidenceState(slot.evidence),
              onboardingAt: slot.evidence.observedAt,
            }),
          ),
        ],
        [
          "Telegram",
          "Optional",
          "telegram",
          L.channelReadiness(Object.assign({}, base, { transport: "telegram" })),
        ],
        [
          "Webhook",
          "Optional",
          "webhook",
          L.channelReadiness(Object.assign({}, base, { transport: "webhook" })),
        ],
        [
          "Email",
          "Optional",
          "email",
          L.channelReadiness(Object.assign({}, base, { transport: "email" })),
        ],
      ];
      rows.push(
        el(
          "tr",
          { class: "group", "data-key": "alerts:" + project.id },
          el(
            "td",
            { colspan: columns.length },
            el(
              "div",
              { class: "row" },
              el("span", { text: project.name }),
              el("span", { class: "grow" }),
              el("button", {
                type: "button",
                class: "quiet",
                "data-key": "route:" + project.id,
                text: "Edit route",
                disabled: !state.evidence.catalog.ok,
                title: state.evidence.catalog.ok
                  ? null
                  : "The saved route could not be read, so it cannot be edited safely",
                onclick: () => editRoute(project, route),
              }),
            ),
          ),
        ),
      );
      const unset = [];
      for (const [name, role, transport, ready] of channels) {
        if (ready.state === "loading") loading += 1;
        if (role === "Optional" && ready.state === "not_configured") {
          unset.push(name);
          continue;
        }
        const nostr = transport === "nip17" || transport === "marmot";
        rows.push(
          el(
            "tr",
            { "data-key": "channel:" + project.id + ":" + transport },
            tableRow(columns, [
              [name, el("span", { class: "sub", text: role })],
              ready.target
                ? el("span", { class: "wrap", text: ready.target })
                : el("span", { class: "muted", text: "\u2014" }),
              [
                status(ready.kind, ready.label),
                el(
                  "span",
                  { class: "sub" },
                  ready.reason,
                  nostr && (ready.state === "not_ready" || ready.state === "not_configured")
                    ? [" ", el("a", { href: "/setup", text: "Set up a project" })]
                    : null,
                ),
              ],
              el("button", {
                type: "button",
                "data-key": "send-test:" + project.id + ":" + transport,
                text: "Send test",
                disabled: state.acting || state.test.sending || !ready.canTest,
                title: ready.canTest
                  ? "Sends one real alert through this channel"
                  : "A test needs a channel that is ready",
                onclick: () => {
                  state.test.projectId = project.id;
                  state.test.transport = transport;
                  sendTest();
                },
              }),
            ]).children,
          ),
        );
      }
      if (unset.length) {
        rows.push(
          el(
            "tr",
            { "data-key": "unset:" + project.id },
            tableRow(columns, [
              [unset.join(", "), el("span", { class: "sub", text: "Optional" })],
              el("span", { class: "muted", text: "\u2014" }),
              [
                status("plain", "Not configured"),
                el("span", { class: "sub", text: "Nothing is saved. Edit the route to add one." }),
              ],
              "",
            ]).children,
          ),
        );
      }
    }
    const editing = projects.find((project) => project.id === state.manage.editingRoute);
    return [
      manageNote(),
      state.test.result ? notice(state.test.result[0], state.test.result[1]) : null,
      card(
        "Alert channels",
        [
          el("span", { class: "count", text: countPhrase(projects.length, "project", "projects") }),
          el("span", { class: "grow" }),
          loading
            ? el("span", { class: "small muted", role: "status", text: "Checking readiness\u2026" })
            : null,
          catalogStale(),
        ],
        el(
          "p",
          { class: "card-note" },
          "Readiness is what the server can verify now. A saved optional channel is Configured, and only a test alert shows that it delivers. A channel that is not set up is Not configured, which is not a failure." +
            (routeState === "unavailable"
              ? " The catalog could not be read, so saved routes are not known."
              : ""),
        ),
        projects.length === 0
          ? el(
              "p",
              { class: "empty" },
              "No project is saved. ",
              el("a", { href: "/setup", text: "Set up a project" }),
            )
          : table(columns, rows),
      ),
      editing ? routeForm(editing) : null,
    ];
  }

  /* ---------------------------------------------------------------- */
  /* Settings: credentials, installation, history                      */
  /* ---------------------------------------------------------------- */

  function credentialAction(row, word, path, body, done, danger) {
    return el("button", {
      type: "button",
      class: danger ? "danger" : "",
      "data-key": word.toLowerCase() + ":" + row.id,
      text: word,
      disabled: state.acting,
      onclick: () =>
        askConfirm(word + " " + row.id, body, word, () => manageChange(path, { id: row.id }, done)),
    });
  }

  function credentialsCard() {
    const rows = state.manage.credentials || [];
    const columns = [
      ["Credential", "name"],
      ["Project", "wrap"],
      ["Purpose", ""],
      ["State", ""],
      ["Public key", "mono optional"],
      ["", "actions right"],
    ];
    return [
      manageNote(),
      card(
        "Credentials",
        [
          el("span", { class: "count", text: String(rows.length) }),
          el("span", { class: "grow" }),
          catalogStale(),
        ],
        el(
          "p",
          { class: "card-note" },
          "Secrets are sealed on the server and are never sent to this page. Only ids, purposes and public keys are listed.",
        ),
        !state.manage.credentialsKnown && rows.length === 0
          ? el("p", {
              class: "empty",
              text:
                ev("catalog") === "loading"
                  ? "Reading credentials\u2026"
                  : "Credentials could not be read. This is not an empty list.",
            })
          : rows.length === 0
            ? el("p", { class: "empty", text: "No credential is stored." })
            : table(
                columns,
                rows.map((row) =>
                  el(
                    "tr",
                    { "data-key": "credential:" + row.id },
                    tableRow(columns, [
                      el("span", { class: "mono", text: row.id }),
                      projectName(row.projectId) || "\u2014",
                      (row.purpose || "").replace(/_/g, " ") || "\u2014",
                      status(row.usable ? "ok" : "warn", row.usable ? "Usable" : "Not usable"),
                      row.publicKey
                        ? el("span", { title: row.publicKey, text: L.shortKey(row.publicKey) })
                        : "\u2014",
                      [
                        credentialAction(
                          row,
                          "Rotate",
                          "/v1/operator/credentials/rotate",
                          "The previous secret stops working.",
                          "Credential rotated.",
                        ),
                        credentialAction(
                          row,
                          "Revoke",
                          "/v1/operator/credentials/revoke",
                          "It can no longer be used.",
                          "Credential revoked.",
                        ),
                        credentialAction(
                          row,
                          "Delete",
                          "/v1/operator/credentials/delete",
                          "The sealed secret is removed.",
                          "Credential deleted.",
                          true,
                        ),
                      ],
                    ]).children,
                  ),
                ),
              ),
        el(
          "div",
          { class: "card-foot" },
          el("span", {
            class: "grow",
            text: "A backup holds the sealed credentials. It does not include plaintext.",
          }),
          el("button", {
            type: "button",
            "data-key": "credential-backup",
            text: "Download credential backup",
            disabled: state.acting,
            onclick: () =>
              manageChange(
                "/v1/operator/credentials/backup",
                {},
                "Backup downloaded. It does not include plaintext.",
                (data) => {
                  const link = document.createElement("a");
                  const address = globalThis.URL.createObjectURL(
                    new globalThis.Blob([JSON.stringify(data)], { type: "application/json" }),
                  );
                  link.href = address;
                  link.download = "watchdog-credentials-backup.json";
                  link.click();
                  setTimeout(() => globalThis.URL.revokeObjectURL(address), 1000);
                },
              ),
          }),
        ),
      ),
    ];
  }

  function switchLine(name, label, current, variable) {
    const next = !current.effective;
    const forced = !current.environment;
    return el(
      "div",
      { class: "setting-row", role: "group", "aria-label": label },
      el("span", { class: "signal", text: label }),
      status(current.effective ? "ok" : "warn", current.effective ? "On" : "Off"),
      el(
        "div",
        { class: "row" },
        el("span", {
          class: "evidence grow",
          text: forced
            ? "Forced off by the server setting " + variable + ". The page cannot turn them on."
            : current.effective
              ? "Allowed by the server and by this page."
              : "Turned off from this page. The server allows them.",
        }),
        el("button", {
          type: "button",
          "data-key": "switch:" + name,
          text: "Turn " + name + (next ? " on" : " off"),
          disabled: state.acting || (forced && next),
          title: forced && next ? variable + " is false on the server" : null,
          onclick: () => {
            const body = {};
            body[name] = next;
            askConfirm(
              (next ? "Turn on " : "Turn off ") + name,
              next
                ? "The page allows " + name + ". The server setting can still force them off."
                : "The page turns " +
                    name +
                    " off until you turn them on again. This is a catalog revision.",
              next ? "Turn on" : "Turn off",
              () =>
                manageChange(
                  "/v1/operator/settings",
                  body,
                  label + (next ? " allowed by the page." : " turned off from the page."),
                ),
            );
          },
        }),
      ),
    );
  }

  function installationCard() {
    const view = state.installation;
    const read = ev("installation");
    if (!view) {
      return card(
        "Installation",
        null,
        el("p", {
          class: "empty",
          text:
            read === "unavailable"
              ? sealMissing()
                ? "Not available without the catalog seal key."
                : "Installation settings could not be read."
              : "Reading installation settings\u2026",
        }),
      );
    }
    const rows = Array.isArray(view.settings) ? view.settings : [];
    const columns = [
      ["Setting", "mono"],
      ["Value", "wrap"],
      ["Source", ""],
    ];
    const retention = view.retention || {};
    return [
      manageNote(),
      card(
        "Installation",
        [
          el("span", { class: "grow" }),
          read === "current"
            ? null
            : pill("warn", L.evidenceNote(state.evidence.installation, Date.now())),
        ],
        el(
          "dl",
          { class: "facts body" },
          fact("Runtime", view.runtime || "unknown"),
          fact("Version", el("span", { class: "mono", text: view.version || "unspecified" })),
          fact("Failed alerts kept", (retention.failedAlertDays || 30) + " days"),
          fact("Closed incidents kept", (retention.closedIncidentDays || 90) + " days"),
        ),
        el(
          "div",
          { class: "rows" },
          view.checks ? switchLine("checks", "Checks", view.checks, "WATCHDOG_ENABLED") : null,
          view.alerts ? switchLine("alerts", "Alerts", view.alerts, "ALERTS_ENABLED") : null,
        ),
      ),
      card(
        "Read-only settings",
        [el("span", { class: "count", text: String(rows.length) })],
        el("p", {
          class: "card-note",
          text: "Set in the server environment. A secret is shown only as set or not set.",
        }),
        rows.length === 0
          ? el("p", { class: "empty", text: "No setting list was returned." })
          : table(
              columns,
              rows.map((row) => tableRow(columns, [row.name, String(row.value), row.source])),
            ),
      ),
    ];
  }

  function historyCard() {
    const gate = catalogGate("Catalog revisions");
    if (gate) return [manageNote(), gate];
    const layer = state.manage.layer || {};
    const removed = Array.isArray(layer.removedMonitors) ? layer.removedMonitors : [];
    const draft = state.manage.draft;
    const columns = [
      ["Revision", "num"],
      ["Published", "num"],
      ["Author", ""],
      ["Hash", "mono optional"],
      ["", "actions right"],
    ];
    return [
      manageNote(),
      card(
        "Catalog revisions",
        [
          el("span", { class: "count", text: String(state.manage.revisions.length) }),
          el("span", { class: "grow" }),
          catalogStale(),
        ],
        state.manage.revisions.length === 0
          ? el("p", { class: "empty", text: "No catalog revision is stored." })
          : table(
              columns,
              state.manage.revisions.map((row) =>
                el(
                  "tr",
                  { "data-key": "revision:" + row.id },
                  tableRow(columns, [
                    String(row.id),
                    stamp(row.at),
                    row.author || "\u2014",
                    row.hash
                      ? el("span", { title: row.hash, text: String(row.hash).slice(0, 12) })
                      : "\u2014",
                    row.id === state.manage.revision
                      ? status("ok", "Current")
                      : el("button", {
                          type: "button",
                          "data-key": "rollback:" + row.id,
                          text: "Roll back",
                          disabled: state.acting,
                          onclick: () =>
                            askConfirm(
                              "Roll back to revision " + row.id,
                              "The running catalog updates on the next cycle.",
                              "Roll back",
                              () =>
                                manageChange(
                                  "/v1/catalog/rollback",
                                  { revision: row.id },
                                  "Rolled back to revision " +
                                    row.id +
                                    ". The running catalog updates on the next cycle.",
                                ),
                            ),
                        }),
                  ]).children,
                ),
              ),
            ),
      ),
      card(
        "Archived monitor history",
        null,
        el("p", {
          class: "card-note",
          text: "A removed monitor keeps the checks already stored for its id.",
        }),
        el(
          "form",
          {
            class: "form-panel",
            onsubmit: (event) => {
              event.preventDefault();
              showHistory(draft.archiveId);
            },
          },
          removed.length
            ? el(
                "div",
                { class: "row" },
                el("span", { class: "small muted", text: "Removed:" }),
                removed.map((id) =>
                  el("button", {
                    type: "button",
                    class: "chip",
                    "data-key": "archive:" + id,
                    text: id,
                    onclick: () => {
                      draft.archiveId = id;
                      showHistory(id);
                    },
                  }),
                ),
              )
            : null,
          el(
            "div",
            { class: "row" },
            manageField("archiveId", "Monitor id"),
            el("button", { type: "submit", text: "Show history", disabled: state.acting }),
          ),
          state.manage.archiveText
            ? el("p", { class: "small wrap", role: "status", text: state.manage.archiveText })
            : null,
        ),
      ),
    ];
  }

  function settingsNav() {
    const section = state.settingsSection || "services";
    return el(
      "nav",
      { class: "settings-nav", "aria-label": "Settings" },
      [
        ["services", "Services"],
        ["alerts", "Alerts"],
        ["credentials", "Credentials"],
        ["installation", "Installation"],
        ["history", "History"],
      ].map(([id, label]) =>
        el("a", {
          href: "#settings/" + id,
          text: label,
          "aria-current": section === id ? "page" : null,
        }),
      ),
    );
  }

  function settingsPanel() {
    const section = state.settingsSection || "services";
    return [
      settingsNav(),
      section === "installation"
        ? installationCard()
        : section === "credentials"
          ? credentialsCard()
          : section === "services"
            ? servicesCard()
            : section === "history"
              ? historyCard()
              : alertsCard(),
    ];
  }

  /* ---------------------------------------------------------------- */
  /* Shell                                                             */
  /* ---------------------------------------------------------------- */

  function tabPanels(overview) {
    const enabled = overview.monitors.filter((monitor) => monitor.enabled);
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
            el(
              "p",
              { class: "empty" },
              "No monitor is configured yet. ",
              el("a", { href: "/setup", text: "Set up a project" }),
            ),
          )
        : null,
      overviewMetrics(overview, enabled),
      overviewCommand(overview, enabled),
      overview.monitors.length ? estateSection(overview) : null,
    ];
  }

  /* The queue beside the posture. With nothing queued the posture takes
     the width, and the queue is one line that says what was checked. */
  function overviewCommand(overview, enabled) {
    const queue = exceptionsSection(overview, enabled);
    if (queue) {
      return el(
        "div",
        { class: "command" },
        el("div", { class: "column" }, queue, recentContext()),
        postureSection(overview, enabled),
      );
    }
    const clear = operatorHealth(overview, enabled).kind === "ok";
    return [
      el(
        "p",
        { class: "quiet-line", role: "status" },
        el("strong", { text: "Needs attention" }),
        clear
          ? state.operator
            ? "Nothing is queued. Monitors, scheduler, incidents and delivery evidence were all read."
            : "Nothing in the read-only monitor view is queued."
          : "Nothing is queued, but the summary above is not an all-clear.",
      ),
      postureSection(overview, enabled, true),
      recentContext(),
    ];
  }

  function installationPills(overview) {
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
  function bootFailed(text) {
    if (state.signingIn) {
      signOut(text + " Nothing was signed in.");
      return;
    }
    state.bootError = text;
  }

  function loadingDashboard() {
    return el(
      "main",
      { class: "page", id: "dashboard-main", "aria-busy": state.bootError ? "false" : "true" },
      brand("compact"),
      state.bootError
        ? [
            notice(
              "bad",
              state.bootError +
                " The console has no data to show yet. It tries again every minute.",
            ),
            el(
              "div",
              { class: "row" },
              el("button", {
                type: "button",
                class: "primary",
                "data-key": "refresh",
                text: "Try again",
                disabled: state.busy,
                onclick: () => refresh(true),
              }),
              el("button", {
                type: "button",
                "data-key": "signout",
                text: "Sign out",
                onclick: () => signOut(""),
              }),
            ),
          ]
        : [
            el("div", { class: "skeleton skeleton-nav" }),
            el("div", { class: "skeleton skeleton-banner" }),
            el("div", { class: "skeleton skeleton-card" }),
            el("p", { class: "muted small", role: "status", text: "Loading dashboard\u2026" }),
          ],
    );
  }

  function sectionTitle() {
    const tab = DASHBOARD_TABS.find(([id]) => id === state.tab);
    return tab &&
      (state.operator || ["incidents", "notifications", "settings"].indexOf(tab[0]) === -1)
      ? tab[1]
      : "Overview";
  }

  function pageNotices() {
    const notices = [evidenceNotice()];
    if (state.message) {
      notices.push(
        state.message.length > 2
          ? el(
              "p",
              { class: "notice bad pinned", role: "alert" },
              state.message[1],
              explainNode(state.message[2]),
              ".",
            )
          : notice(state.message[0] + " pinned", state.message[1]),
      );
    }
    if (state.undoIds.length) {
      notices.push(
        el(
          "p",
          { class: "notice ok", role: "status" },
          el("span", { class: "grow", text: "Dismissed." }),
          el("button", {
            type: "button",
            "data-key": "undo-dismiss",
            text: "Undo",
            onclick: async () => {
              const ids = state.undoIds.slice();
              state.undoIds = [];
              for (const id of ids) {
                await api("/v1/outbox/" + encodeURIComponent(id) + "/restore", {
                  method: "POST",
                  body: {},
                });
              }
              await refresh(false);
            },
          }),
        ),
      );
    }
    if (!state.operator) {
      /* The Overview banner says the same when nothing else is wrong. */
      const said =
        state.tab === "overview" &&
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

  function dashboardView() {
    const overview = state.overview;
    const home = (kind, ...marks) =>
      el(
        "a",
        {
          class: kind,
          href: "#overview",
          "aria-label": "Watchdog by NostrMash",
          onclick: (event) => {
            event.preventDefault();
            navigate("overview");
          },
        },
        marks,
      );
    return el(
      "div",
      { class: "shell" + (state.collapsed ? " collapsed" : "") },
      el("a", { class: "skip", href: "#dashboard-main", text: "Skip to content" }),
      el(
        "aside",
        { class: "sidebar" },
        home("sidebar-brand", brand("compact"), brand("mark")),
        navBar(),
        el(
          "div",
          { class: "sidebar-foot" },
          el(
            "button",
            {
              type: "button",
              "data-key": "collapse",
              "aria-expanded": state.collapsed ? "false" : "true",
              "aria-label": state.collapsed ? "Expand sidebar" : "Collapse sidebar",
              onclick: () => {
                state.collapsed = !state.collapsed;
                render();
              },
            },
            icon(state.collapsed ? "expand" : "collapse"),
            el("span", { class: "nav-label", text: "Collapse" }),
          ),
        ),
      ),
      el(
        "div",
        { class: "workspace" },
        el(
          "header",
          { class: "topbar" },
          home("topbar-brand", brand("compact")),
          el(
            "div",
            { class: "grow" },
            el("h1", { id: "section-heading", tabindex: "-1", text: sectionTitle() }),
            el(
              "div",
              { class: "context-line" },
              el("span", { text: state.operator ? "Operator" : "Read-only" }),
              el(
                "span",
                {},
                ev("overview") === "current" ? "Updated " : "Last successful read ",
                since(state.evidence.overview.observedAt || overview.generatedAt, Date.now()),
              ),
              installationPills(overview),
            ),
          ),
          el(
            "div",
            { class: "topbar-actions" },
            themeButton(),
            el(
              "button",
              {
                type: "button",
                "data-key": "refresh",
                disabled: state.busy,
                "aria-busy": state.busy ? "true" : "false",
                title: "Refresh (R)",
                onclick: () => refresh(true),
              },
              icon("refresh"),
              "Refresh",
            ),
            el("button", {
              type: "button",
              class: "quiet",
              "data-key": "signout",
              text: "Sign out",
              onclick: () => signOut(""),
            }),
          ),
        ),
        mobileNav(),
        el(
          "main",
          { class: "page", id: "dashboard-main" },
          pageNotices(),
          tabPanels(overview),
          el("p", {
            id: "live",
            class: "live",
            role: "status",
            text: (state.message && state.message[1]) || "",
          }),
          confirmDialog(),
        ),
      ),
    );
  }

  function confirmDialog() {
    const pending = state.confirm;
    if (!pending) return null;
    const close = () => {
      state.confirm = null;
      state.focusReturn = state.confirmReturn;
      render();
    };
    return el(
      "dialog",
      {
        id: "confirm-dialog",
        class: "confirm",
        "aria-labelledby": "confirm-title",
        oncancel: (event) => {
          event.preventDefault();
          close();
        },
      },
      el("h2", { id: "confirm-title", text: pending.title }),
      el("p", { text: pending.body }),
      el(
        "div",
        { class: "row" },
        el("button", {
          type: "button",
          "data-key": "confirm-cancel",
          text: "Cancel",
          onclick: close,
        }),
        el("button", {
          type: "button",
          class: "danger",
          "data-key": "confirm-accept",
          text: pending.label,
          onclick: () => {
            const action = pending.action;
            close();
            action();
          },
        }),
      ),
    );
  }

  /* Redraws the dashboard and gives the focus back to the control that had it. */
  function render() {
    if (view === "public") return;
    const active = document.activeElement;
    const key = active && app.contains(active) ? active.dataset.key : undefined;
    const selection =
      active && typeof active.selectionStart === "number"
        ? [active.selectionStart, active.selectionEnd]
        : null;
    if (!state.token) replace(app, signInView());
    else if (!state.overview) replace(app, loadingDashboard());
    else replace(app, dashboardView());
    const title = state.token && state.overview ? sectionTitle() + " \u00b7 Watchdog" : "Watchdog";
    if (document.title !== title) document.title = title;
    if (!state.token) {
      const input = app.querySelector("input");
      if (input && document.activeElement !== input) input.focus();
    }
    const dialog = document.getElementById("confirm-dialog");
    const moveHeading = state.focusHeading && !state.confirm;
    const back = state.focusReturn;
    state.focusHeading = false;
    state.focusReturn = "";
    if (state.confirm && dialog && !dialog.open) {
      dialog.showModal();
      const accept = dialog.querySelector('[data-key="confirm-accept"]');
      if (accept) accept.focus();
      return;
    }
    if (back) {
      const node = app.querySelector('[data-key="' + back + '"]');
      if (node) node.focus();
      return;
    }
    if (moveHeading) {
      const heading = app.querySelector("#section-heading") || app.querySelector("h2");
      if (heading) heading.focus({ preventScroll: true });
      return;
    }
    if (!key) return;
    for (const node of app.querySelectorAll("[data-key]")) {
      if (node.dataset.key !== key) continue;
      if (document.activeElement !== node) node.focus({ preventScroll: true });
      if (selection && node.setSelectionRange) {
        try {
          node.setSelectionRange(selection[0], selection[1]);
        } catch {
          /* The control has no text selection. */
        }
      }
      break;
    }
  }

  function startOperator() {
    state.token = storedToken();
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
      if (!state.token || view === "public" || state.busy || state.confirm) return;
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
      const inside = active && app.contains(active);
      const choosing = inside && active.tagName === "SELECT";
      const typing =
        inside && (active.tagName === "TEXTAREA" || active.getAttribute("type") === "search");
      if (!document.hidden && !choosing && !typing && !state.confirm) refresh(false);
    }, 60000);
  }

  if (view === "operator") startOperator();
})();
