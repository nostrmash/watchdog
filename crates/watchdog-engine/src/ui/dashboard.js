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
    utcDate,
    latency,
    deliveryWords,
    checkTypes,
    kindLabel,
    typePicker,
    explain,
    explainNode,
    svgEl,
    latencyChart,
    uptimeChart,
    bars,
    notice,
    tableRow,
    table,
    storedTheme,
    applyTheme,
    brand,
    icon,
  } = document.watchdogUi;
  const L = document.watchdogLogic;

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
    ["Availability", "state"],
    ["Monitor", ""],
    ["Security", "medium"],
    ["Last check", "num wide"],
    ["Latency", "num right wide optional-latency"],
    ["Error", "wide optional"],
    ["Daily uptime", "uptime"],
    ["30 days", "num right"],
    ["90 days", "num right"],
  ];

  const CHECK_COLUMNS = [
    ["Checked", "num"],
    ["Result", ""],
    ["Latency", "num right"],
    ["Error", "mono"],
  ];

  const INCIDENT_COLUMNS = [
    ["Monitor", ""],
    ["Severity", ""],
    ["Opened", "num"],
    ["Lasted", "num right"],
    ["Closed because", "wide"],
  ];

  /* How many refreshes pass between reloads of the daily totals. */
  const DAILY_EVERY = 10;

  const state = {
    token: "",
    signInError: "",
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
    failed: [],
    dismissed: [],
    failedCounts: { active: 0, dismissed: 0 },
    deliveries: [],
    expanded: {},
    detail: {},
    silence: {},
    maintenance: {},
    message: null,
    loadError: "",
    busy: false,
    /* One operator action at a time, so a double click cannot start two windows. */
    acting: false,
    refreshes: 0,
    test: { projectId: "", transport: "nip17", result: null },
    manage: {
      revision: null,
      layer: null,
      revisions: [],
      credentials: [],
      note: "",
      archiveText: "",
      draft: {},
      fieldErrors: {},
      error: "",
      rosterPhase: "",
      editingRoute: false,
    },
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
    alertReady: {},
    maintenanceNote: {},
    system: null,
    deliveryFilter: "all",
    theme: storedTheme(),
    collapsed: false,
    timelineRange: "",
    settingsFormOpen: false,
    evidence: {
      incidents: L.emptyEvidence(),
      failed: L.emptyEvidence(),
      deliveries: L.emptyEvidence(),
      overview: L.emptyEvidence(),
    },
    expandedDelivery: {},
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
    ["stale", "Stale"],
    ["degraded", "Degraded"],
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
    return {
      tab: !allowed ? "overview" : tab === "admin" ? "settings" : tab,
      monitorId: tab === "settings" || tab === "admin" ? "" : parts[1] || "",
      settingsSection:
        tab === "admin"
          ? "alerts"
          : ["services", "alerts", "credentials", "installation", "history"].indexOf(parts[1]) >= 0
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
    if (route.tab === "monitors") {
      state.monitorFilterKind = route.state || "all";
      state.monitorFilter = route.monitorId ? "" : route.q;
      state.monitorProject = route.monitorId ? "" : route.project;
    }
    if (route.tab === "incidents" && route.state) state.incidentFilter = route.state;
    if (route.monitorId) {
      state.monitorFilterKind = "all";
      state.monitorFilter = "";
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
      overview: null,
      daily: {},
      openIncidents: [],
      closedIncidents: [],
      failed: [],
      dismissed: [],
      failedCounts: { active: 0, dismissed: 0 },
      deliveries: [],
      evidence: {
        incidents: L.emptyEvidence(),
        failed: L.emptyEvidence(),
        deliveries: L.emptyEvidence(),
        overview: L.emptyEvidence(),
      },
      expanded: {},
      expandedDelivery: {},
      detail: {},
      message: null,
      loadError: "",
      refreshes: 0,
      monitorFilterKind: "all",
      monitorFilter: "",
      monitorProject: "",
      incidentFilter: "all",
    });
    state.manage = {
      revision: null,
      layer: null,
      revisions: [],
      credentials: [],
      note: "",
      archiveText: "",
      draft: {},
      fieldErrors: {},
      error: "",
      rosterPhase: "",
      editingRoute: false,
    };
    state.confirm = null;
    render();
  }

  async function refresh(withDaily) {
    if (!state.token || state.busy) return;
    state.busy = true;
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
        state.evidence.overview = L.applyEvidence(
          state.evidence.overview,
          { ok: false, error: "overview" },
          Date.now(),
        );
        state.loadError = state.overview
          ? "The latest monitor refresh failed. Showing the last successful observation, marked stale."
          : "The server answered " + overview.status + ".";
        return;
      }
      state.loadError = "";
      state.refreshes += 1;
      state.overview = overview.data;
      state.evidence.overview = L.applyEvidence(state.evidence.overview, { ok: true }, Date.now());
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
        const [open, closed, failed, dismissed, deliveries] = await Promise.all([
          api("/v1/incidents?status=open&limit=100"),
          api("/v1/incidents?status=closed&limit=20"),
          api("/v1/outbox/failed"),
          api("/v1/outbox/failed?dismissed=true"),
          api("/v1/outbox/evidence"),
        ]);
        const partial = [];
        if (open.ok) {
          state.openIncidents = open.data.incidents || [];
          state.evidence.incidents = L.applyEvidence(
            state.evidence.incidents,
            { ok: true },
            Date.now(),
          );
        } else {
          state.evidence.incidents = L.applyEvidence(
            state.evidence.incidents,
            { ok: false, error: "incidents" },
            Date.now(),
          );
          partial.push("open incidents");
        }
        if (closed.ok) state.closedIncidents = closed.data.incidents || [];
        else if (state.closedIncidents.length) partial.push("closed incidents");
        if (failed.ok) {
          state.failed = failed.data.alerts || [];
          state.failedCounts = {
            active: failed.data.active || 0,
            dismissed: failed.data.dismissed || 0,
          };
          state.evidence.failed = L.applyEvidence(state.evidence.failed, { ok: true }, Date.now());
        } else {
          state.evidence.failed = L.applyEvidence(
            state.evidence.failed,
            { ok: false, error: "failed" },
            Date.now(),
          );
          partial.push("delivery failures");
        }
        if (dismissed.ok) state.dismissed = dismissed.data.alerts || [];
        if (deliveries.ok) {
          state.deliveries = deliveries.data.deliveries || [];
          state.evidence.deliveries = L.applyEvidence(
            state.evidence.deliveries,
            { ok: true },
            Date.now(),
          );
        } else {
          state.evidence.deliveries = L.applyEvidence(
            state.evidence.deliveries,
            { ok: false, error: "deliveries" },
            Date.now(),
          );
          partial.push("delivery evidence");
        }
        if (partial.length) {
          state.loadError =
            "Some evidence could not be refreshed (" +
            partial.join(", ") +
            "). Last successful observations remain visible and are marked stale.";
        }
        await loadManage();
        if (state.tab === "settings" && state.settingsSection === "alerts") {
          await loadAlertReadiness();
        }
      }
      if (state.tab === "system") await loadSystem(true);
      if (withDaily) Object.keys(state.expanded).forEach((id) => loadDetail(id));
    } catch {
      if (!state.overview) {
        signOut("The server could not be reached. Nothing was signed in.");
        return;
      }
      state.evidence.overview = L.applyEvidence(
        state.evidence.overview,
        { ok: false, error: "unreachable" },
        Date.now(),
      );
      state.loadError =
        "The server could not be reached. Showing the last successful observation, marked stale.";
    } finally {
      state.busy = false;
      state.signingIn = false;
      render();
    }
  }

  async function loadDetail(id, before) {
    if (!state.detail[id]) {
      state.detail[id] = { loading: true };
      render();
    }
    const older = Boolean(before);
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
          windows: older ? previous.windows : uptime.data.windows,
          checks: older
            ? (previous.checks || []).concat(history.data.checks || [])
            : history.data.checks,
          days: older ? previous.days : uptime.data.days,
          nextBefore: history.data.nextBefore || null,
        };
      } else if (!older) state.detail[id] = { error: "The history could not be loaded." };
    } catch {
      if (!older) state.detail[id] = { error: "The history could not be loaded." };
    }
    render();
  }

  async function loadSystem(quiet) {
    if (!state.token || !state.operator || state.systemLoading) return;
    state.systemLoading = true;
    try {
      const [transports, diagnostics] = await Promise.all([
        api("/v1/status/transports"),
        api("/v1/diagnostics/monitors"),
      ]);
      state.system = {
        transports: transports.ok ? transports.data : null,
        diagnostics: diagnostics.ok ? diagnostics.data : null,
        error:
          transports.ok || diagnostics.ok
            ? ""
            : "Transport and heartbeat details could not be loaded.",
      };
    } catch {
      state.system = {
        transports: null,
        diagnostics: null,
        error: "Transport and heartbeat details could not be loaded.",
      };
    }
    state.systemLoading = false;
    if (!quiet) render();
  }

  function toggle(id) {
    if (state.expanded[id]) {
      delete state.expanded[id];
      if (state.tab === "monitors" && currentRoute().monitorId === id) navigate("monitors");
    } else {
      state.expanded[id] = true;
      loadDetail(id);
      if (state.tab === "monitors") navigate("monitors", id);
    }
    render();
  }

  /* A test alert is stored under `test-` and its project id. */
  function projectName(id) {
    const project = ((state.overview && state.overview.projects) || []).find(
      (item) => item.id === id,
    );
    return project ? project.name : id || "";
  }

  function monitorName(id) {
    const overview = state.overview || { monitors: [], projects: [] };
    const monitor = overview.monitors.find((item) => item.id === id);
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
    state.test.result = null;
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
          "The test alert was refused: " + (result.data.error || "HTTP " + result.status) + ".",
        ];
      }
    } catch {
      state.test.result = ["bad", "The server could not be reached."];
    }
    await refresh(false);
    render();
  }

  function themeButton() {
    return el(
      "div",
      { class: "theme-switch", role: "group", "aria-label": "Theme" },
      ["system", "light", "dark"].map((value) =>
        el("button", {
          type: "button",
          class: state.theme === value ? "active" : "",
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
                text: state.tokenVisible ? "Hide token" : "Show token",
                onclick: () => {
                  state.tokenVisible = !state.tokenVisible;
                  render();
                },
              }),
              themeButton(),
            ),
            el("button", {
              class: "primary",
              type: "submit",
              disabled: state.signingIn,
              text: state.signingIn ? "Signing in" : "Sign in",
            }),
            state.publicStatus
              ? el("p", { class: "small" }, el("a", { href: "/status", text: "Public status" }))
              : null,
            el("p", {
              class: "small muted",
              text: "Paste OPERATOR_TOKEN, or STATUS_READ_TOKEN for a read-only view. It stays in this tab until you sign out or close it, and is sent only to this server.",
            }),
          ),
        ),
      ),
    );
  }

  function notificationAttentionCount() {
    const active = state.deliveries.filter(
      (row) => row && (row.state === "retrying" || row.state === "queued"),
    ).length;
    const failed = L.reportedCount(state.failed.length, state.failedCounts.active).total;
    return { total: failed + active, active, failed };
  }

  function navAttention(tabId) {
    if (!state.operator) return null;
    if (tabId === "incidents" && state.openIncidents.length) {
      return { count: state.openIncidents.length, kind: "bad" };
    }
    if (tabId === "notifications") {
      const { total, active } = notificationAttentionCount();
      if (!total) return null;
      return { count: total, kind: active > 0 ? "bad" : "warn" };
    }
    return null;
  }

  function evidenceReady(name) {
    return L.evidenceCurrent(state.evidence[name]);
  }

  function evidenceHeld(name) {
    return L.evidenceKnown(state.evidence[name]);
  }

  /* A service can be up while its advisory feed is old. That is not a healthy shield. */
  function advisoryGap(monitor) {
    return L.coverageGap(monitor);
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
        el("span", {
          class: "grow",
          text:
            (item.active
              ? "In maintenance until " + clock(item.endsAt)
              : "Maintenance planned from " +
                clock(item.startsAt) +
                " until " +
                clock(item.endsAt)) +
            (item.note ? ". " + item.note : "") +
            ". The monitor is not checked during a window.",
        }),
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
    const heading = el("h3", { text: "Maintenance" });
    if (!state.operator)
      return lines.length > 0 ? el("div", { class: "maintenance" }, heading, lines) : null;
    const minutes = state.maintenance[monitor.id] || MAINTENANCE_CHOICES[1][0];
    const note = state.maintenanceNote[monitor.id] || "";
    return el(
      "div",
      { class: "maintenance" },
      heading,
      lines,
      el(
        "div",
        { class: "row" },
        el(
          "select",
          {
            "aria-label": "Maintenance for",
            "data-key": "maintenance-for:" + monitor.id,
            onchange: (event) => {
              state.maintenance[monitor.id] = Number(event.target.value);
            },
          },
          MAINTENANCE_CHOICES.map(([value, label]) =>
            el("option", { value, selected: value === minutes, text: label }),
          ),
        ),
        el(
          "label",
          { class: "field grow" },
          "Note",
          el("input", {
            type: "text",
            "data-key": "maintenance-note:" + monitor.id,
            value: note,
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
          onclick: () => {
            const body = { minutes: state.maintenance[monitor.id] || MAINTENANCE_CHOICES[1][0] };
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
      ),
    );
  }

  function detailView(monitor) {
    const availability = L.availabilityOf(monitor);
    const coverage = monitor.security ? L.coverageOf(monitor.security) : null;
    return el(
      "div",
      { class: "detail-panel" },
      el(
        "div",
        { class: "facts" },
        el(
          "div",
          {},
          el("div", { class: "small muted", text: "Availability" }),
          el("span", { class: "pill " + availability.kind, text: availability.label }),
        ),
        el(
          "div",
          {},
          el("div", { class: "small muted", text: "Security coverage" }),
          coverage
            ? el("span", { class: "pill " + coverage.kind, text: coverage.label })
            : el("div", { text: "No vendor feed" }),
        ),
        el(
          "div",
          {},
          el("div", { class: "small muted", text: "Last check" }),
          el("div", {
            class: "telemetry",
            text: ago(
              monitor.lastCheckAt,
              (state.overview && state.overview.generatedAt) || Date.now(),
            ),
          }),
        ),
      ),
      historyView(monitor),
      maintenanceView(monitor),
    );
  }

  function historyView(monitor) {
    const id = monitor.id;
    const detail = state.detail[id] || { loading: true };
    if (detail.loading) return el("p", { class: "muted", text: "Loading\u2026" });
    if (detail.error) return el("p", { class: "muted", text: detail.error });
    const windows = ["24h", "7d", "30d", "90d"].map((name) => {
      const totals = detail.windows[name] || {};
      return el(
        "div",
        { class: "window" },
        el("div", { class: "small muted", text: "Last " + name }),
        el("div", { class: "value", text: percent(totals.uptime) }),
        el("div", {
          class: "small muted",
          text:
            (totals.checks || 0) +
            " checks, " +
            (totals.down || 0) +
            " down, average " +
            latency(totals.averageLatencyMs),
        }),
      );
    });
    const rows = detail.checks.map((check) => {
      const [kind, label] = STATUS[check.status] || STATUS.unknown;
      return tableRow(CHECK_COLUMNS, [
        clock(check.at),
        el("span", { class: "pill " + kind, text: label }),
        latency(check.latencyMs),
        check.errorClass || "",
      ]);
    });
    return el(
      "div",
      {},
      el(
        "div",
        { class: "facts" },
        el(
          "div",
          {},
          el("div", { class: "small muted", text: "Last success" }),
          el("div", {
            text: ago(
              monitor.lastSuccessAt,
              (state.overview && state.overview.generatedAt) || Date.now(),
            ),
          }),
        ),
        el(
          "div",
          {},
          el("div", { class: "small muted", text: "Failures in a row" }),
          el("div", { class: "num", text: String(monitor.consecutiveFailures || 0) }),
        ),
        el(
          "div",
          {},
          el("div", { class: "small muted", text: "Last error" }),
          el("div", { text: monitor.errorClass || "None" }),
        ),
      ),
      el("div", { class: "windows" }, windows),
      el("h3", { text: "Latency" }),
      latencyChart(detail.checks) ||
        el("p", { class: "muted", text: "Not enough latency samples for a chart." }),
      el("h3", { text: "Uptime" }),
      uptimeChart(detail.days) ||
        el("p", { class: "muted", text: "No daily uptime is stored for a chart." }),
      detail.checks.length === 0
        ? el("p", { class: "muted", text: "No checks are recorded for this monitor." })
        : table(CHECK_COLUMNS, rows),
      detail.nextBefore
        ? el("button", {
            type: "button",
            "data-key": "more:" + id,
            text: "Load earlier checks",
            onclick: () => loadDetail(id, detail.nextBefore),
          })
        : null,
    );
  }

  function recordedPercent(ratio, days) {
    const coverage = L.uptimeCoverage(days);
    const value = percent(ratio);
    if (!coverage.partial) return value;
    return [
      value,
      el("div", {
        class: "small muted",
        text: coverage.recorded === 0 ? "no history" : coverage.recorded + "d",
      }),
    ];
  }

  function monitorProject(id) {
    const overview = state.overview || { monitors: [], projects: [] };
    const monitor = overview.monitors.find((item) => item.id === id);
    if (monitor) return projectName(monitor.projectId);
    const project = overview.projects.find((item) => "test-" + item.id === id);
    return project ? project.name : "";
  }

  function monitorRows(monitor, now) {
    const availability = L.availabilityOf(monitor);
    const coverage = monitor.security ? L.coverageOf(monitor.security) : null;
    const daily = state.daily[monitor.id] || {};
    const uptime = daily.uptime || {};
    const open = Boolean(state.expanded[monitor.id]);
    const rows = [
      tableRow(MONITOR_COLUMNS, [
        el("span", { class: "pill " + availability.kind, text: availability.label }),
        [
          el("button", {
            class: "link monitor-name",
            type: "button",
            "data-key": "toggle:" + monitor.id,
            "aria-expanded": open ? "true" : "false",
            text: monitor.name,
            onclick: () => toggle(monitor.id),
          }),
          el("div", {
            class: "small muted",
            text: kindLabel(monitor.kind) + (monitor.public ? " \u00b7 public" : ""),
          }),
          monitor.maintenance
            ? el("div", {
                class: "small muted",
                text: "Maintenance until " + clock(monitor.maintenance.endsAt),
              })
            : null,
        ],
        coverage
          ? el("span", {
              class: "pill " + coverage.kind,
              text: coverage.label,
              title: coverage.detail,
            })
          : el("span", { class: "muted", text: "\u2014" }),
        ago(monitor.lastCheckAt, now),
        latency(monitor.latencyMs),
        monitor.errorClass || "\u2014",
        bars(state.firstDay, daily.days),
        recordedPercent(uptime["30d"], daily.days),
        recordedPercent(uptime["90d"], daily.days),
      ]),
    ];
    if (open) {
      rows.push(
        el(
          "tr",
          { class: "detail" },
          el("td", { colspan: MONITOR_COLUMNS.length }, detailView(monitor)),
        ),
      );
    }
    return rows;
  }

  function monitorRank(monitor) {
    if (monitor.maintenance) return 5;
    if (monitor.status === "disabled") return 6;
    if (monitor.status === "down") return 0;
    if (monitor.status === "degraded" || monitor.status === "misconfigured" || advisoryGap(monitor))
      return 1;
    if (monitor.stale) return 2;
    if (monitor.status === "unknown") return 3;
    return 4;
  }

  function monitorMatchesKind(monitor) {
    const kind = state.monitorFilterKind;
    if (kind === "all") return true;
    if (kind === "healthy") {
      return (
        monitor.status === "healthy" &&
        !monitor.stale &&
        !monitor.maintenance &&
        !advisoryGap(monitor)
      );
    }
    if (kind === "down") return monitor.status === "down";
    if (kind === "stale") return Boolean(monitor.stale);
    if (kind === "maintenance") return Boolean(monitor.maintenance);
    if (kind === "degraded") {
      return monitor.status === "degraded" || monitor.status === "misconfigured";
    }
    if (kind === "security") return advisoryGap(monitor);
    if (kind === "paused") return monitor.enabled === false || monitor.status === "disabled";
    return true;
  }

  function monitorMatches(monitor) {
    if (!monitorMatchesKind(monitor)) return false;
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

  function monitorFilterChips() {
    return el(
      "div",
      { class: "chip-row", role: "group", "aria-label": "Filter monitors" },
      MONITOR_QUICK_FILTERS.map(([id, label]) => {
        const count = (state.overview ? state.overview.monitors : []).filter((monitor) => {
          const previous = state.monitorFilterKind;
          state.monitorFilterKind = id;
          const matches = monitorMatchesKind(monitor);
          state.monitorFilterKind = previous;
          return matches;
        }).length;
        return el("button", {
          type: "button",
          class: "chip" + (state.monitorFilterKind === id ? " active" : ""),
          "aria-pressed": state.monitorFilterKind === id ? "true" : "false",
          "data-key": "chip:" + id,
          text: label + " " + count,
          onclick: () => {
            const params = new URLSearchParams();
            if (id !== "all") params.set("state", id);
            if (state.monitorProject) params.set("project", state.monitorProject);
            if (state.monitorFilter) params.set("q", state.monitorFilter);
            const query = params.toString();
            location.hash = "monitors" + (query ? "?" + query : "");
          },
        });
      }),
    );
  }

  function operatorHealth(overview, monitors) {
    const running = monitors.filter((monitor) => monitor.enabled && !monitor.maintenance);
    const down = running.filter((monitor) => monitor.status === "down").length;
    const stale = running.filter((monitor) => monitor.stale).length;
    const unknown = running.filter(
      (monitor) => monitor.status === "unknown" || monitor.status === "misconfigured",
    ).length;
    const degraded = running.filter((monitor) => monitor.status === "degraded").length;
    const scheduler = overview.scheduler || {};
    const { active } = notificationAttentionCount();
    if (state.loadError && !overview) {
      return { kind: "bad", text: "Dashboard data could not be loaded." };
    }
    if (state.evidence.overview.stale || state.evidence.overview.failed) {
      return {
        kind: "warn",
        text: "Monitor evidence is stale. The last successful observation is shown and is not a current all-clear.",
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
      const open = state.operator && evidenceHeld("incidents") ? state.openIncidents.length : 0;
      return {
        kind: "bad",
        text:
          down +
          " monitor" +
          (down === 1 ? " is" : "s are") +
          " down" +
          (open ? " and " + open + " incident" + (open === 1 ? " is" : "s are") + " open" : "") +
          ". Open Monitors to inspect checks and history.",
      };
    }
    if (state.operator && !evidenceReady("incidents")) {
      return {
        kind: "warn",
        text: evidenceHeld("incidents")
          ? "Incident evidence is stale. An earlier list is not proof of the current incident state."
          : "Incident evidence is unavailable. An empty list is not proof that nothing is open.",
      };
    }
    if (state.operator && state.openIncidents.length > 0) {
      const count = state.openIncidents.length;
      return {
        kind: "bad",
        text:
          count +
          " open incident" +
          (count === 1 ? "" : "s") +
          ". Review incidents and acknowledge or silence reminders.",
      };
    }
    if (state.operator && (!evidenceReady("deliveries") || !evidenceReady("failed"))) {
      return {
        kind: "warn",
        text: "Delivery evidence is unavailable or stale. Relay acceptance cannot be assumed.",
      };
    }
    if (active > 0) {
      return {
        kind: "bad",
        text:
          active +
          " alert" +
          (active === 1 ? " is" : "s are") +
          " still queued or retrying in the outbox.",
      };
    }
    if (unknown > 0 || degraded > 0) {
      return {
        kind: "warn",
        text:
          unknown +
          degraded +
          " monitor" +
          (unknown + degraded === 1 ? " is" : "s are") +
          " degraded, misconfigured, or unknown.",
      };
    }
    if (stale > 0) {
      return {
        kind: "warn",
        text:
          stale +
          " monitor" +
          (stale === 1 ? " lacks" : "s lack") +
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
          advisory +
          " service" +
          (advisory === 1 ? "" : "s") +
          " lack complete vendor security coverage.",
      };
    }
    const failedTotal = L.reportedCount(state.failed.length, state.failedCounts.active).total;
    if (state.operator && failedTotal > 0) {
      return {
        kind: "warn",
        text:
          failedTotal +
          " terminal delivery failure" +
          (failedTotal === 1 ? "" : "s") +
          " on record.",
      };
    }
    if (
      typeof scheduler.catalogRevision === "number" &&
      typeof scheduler.headRevision === "number" &&
      scheduler.catalogRevision !== scheduler.headRevision
    ) {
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

  function overviewMetrics(overview, monitors) {
    const running = monitors.filter((monitor) => monitor.enabled && !monitor.maintenance);
    const down = running.filter((monitor) => monitor.status === "down").length;
    const degraded = running.filter(
      (monitor) => monitor.status === "degraded" || monitor.status === "misconfigured",
    ).length;
    const paused = overview.monitors.filter(
      (monitor) => !monitor.enabled || monitor.status === "disabled",
    ).length;
    const maintenance = overview.monitors.filter((monitor) => monitor.maintenance).length;
    const gaps = running.filter(advisoryGap).length;
    const open = evidenceHeld("incidents") ? state.openIncidents.length : null;
    const stale =
      state.evidence.overview.stale ||
      state.evidence.overview.failed ||
      monitors.some((monitor) => monitor.stale);
    const cells = [
      ["Running", String(running.length), stale || !running.length ? "warn" : "", "monitors"],
      ["Down", String(down), down ? "bad" : stale ? "warn" : "ok", "monitors"],
      ["Degraded", String(degraded), degraded || stale ? "warn" : "ok", "monitors"],
      [
        "Incidents",
        open === null ? "—" : String(open),
        open === null || stale ? "warn" : open ? "bad" : "ok",
        "incidents",
      ],
      ["Coverage gaps", String(gaps), gaps || stale ? "warn" : "ok", "security"],
      [
        "Paused / maint.",
        paused + maintenance ? String(paused + maintenance) : "0",
        stale ? "warn" : "",
        "monitors",
      ],
    ];
    return el(
      "div",
      { class: "metrics", role: "group", "aria-label": "Operational summary" },
      cells.map(([label, value, kind, tab]) =>
        el(
          "button",
          {
            type: "button",
            class: "metric " + kind,
            onclick: () => navigate(tab),
          },
          el("span", { class: "kicker", text: label }),
          el("span", { class: "value", text: value }),
        ),
      ),
    );
  }

  function estateSection(overview) {
    return el(
      "section",
      { class: "card" },
      el(
        "header",
        {},
        el("h2", { text: "Estate" }),
        el("span", {
          class: "small muted",
          text: overview.monitors.length + " configured monitors",
        }),
      ),
      el(
        "div",
        { class: "body estate" },
        overview.projects.map((project) => {
          const rows = overview.monitors.filter((monitor) => monitor.projectId === project.id);
          return el(
            "div",
            { class: "estate-project" },
            el(
              "header",
              {},
              el("strong", { text: project.name }),
              el("span", {
                class: "small muted",
                text: rows.length + (rows.length === 1 ? " monitor" : " monitors"),
              }),
            ),
            rows.map((monitor) => {
              const availability = L.availabilityOf(monitor);
              const coverage = monitor.security ? L.coverageOf(monitor.security) : null;
              const staleEvidence = state.evidence.overview.stale || state.evidence.overview.failed;
              return el(
                "button",
                {
                  type: "button",
                  class: "estate-row link",
                  onclick: () => navigate("monitors", monitor.id),
                },
                el("span", {
                  class: "pill " + (staleEvidence ? "warn" : availability.kind),
                  text: staleEvidence ? availability.label + " · stale" : availability.label,
                }),
                el("span", { text: monitor.name }),
                coverage
                  ? el("span", {
                      class: "pill " + (staleEvidence ? "warn" : coverage.kind),
                      text: staleEvidence ? coverage.label + " · stale" : coverage.label,
                    })
                  : el("span", { class: "muted small", text: "—" }),
                el("span", { class: "telemetry", text: latency(monitor.latencyMs) }),
              );
            }),
          );
        }),
      ),
    );
  }

  function recentContext() {
    if (!state.operator || !evidenceHeld("incidents")) return null;
    const closed = state.closedIncidents.slice(0, 4);
    if (closed.length === 0) return null;
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: "Recent recoveries" })),
      el(
        "div",
        { class: "body coverage-list" },
        closed.map((incident) =>
          el(
            "button",
            {
              type: "button",
              class: "coverage-row link",
              onclick: () => navigate("incidents"),
            },
            el("span", {
              class: "pill " + (SEVERITY[incident.severity] || "plain"),
              text: incident.severity,
            }),
            el(
              "span",
              {},
              el("strong", { text: monitorName(incident.monitorId) }),
              el("span", {
                class: "small muted",
                text:
                  " · closed" +
                  (typeof incident.durationMs === "number"
                    ? " after " + duration(incident.durationMs)
                    : "") +
                  (incident.closeReason ? " · " + incident.closeReason : ""),
              }),
            ),
          ),
        ),
      ),
    );
  }

  function operatorBanner(overview, monitors) {
    const health = operatorHealth(overview, monitors);
    return el("div", {
      class: "banner " + health.kind,
      role: "status",
      text: health.text,
    });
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
          "aria-label": label,
          onclick: (event) => {
            event.preventDefault();
            navigate(id);
          },
        },
        icon(id),
        el("span", { class: "nav-label", text: label }),
        badge
          ? el("span", {
              class: "nav-badge " + badge.kind,
              text: String(badge.count),
            })
          : null,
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

  function postureSection(overview, monitors) {
    const running = monitors.filter((monitor) => monitor.enabled && !monitor.maintenance);
    const down = running.filter((monitor) => monitor.status === "down").length;
    const stale = running.filter((monitor) => monitor.stale).length;
    const unknown = running.filter((monitor) => monitor.status === "unknown").length;
    const notHealthy = running.filter(
      (monitor) =>
        monitor.status !== "healthy" && monitor.status !== "down" && monitor.status !== "unknown",
    ).length;
    const secured = overview.monitors.filter((monitor) => monitor.security);
    const advisory = running.filter((monitor) => advisoryGap(monitor)).length;
    const scheduler = overview.scheduler || {};
    const schedulerState = scheduler.state || "uninitialized";
    const overviewStale = state.evidence.overview.stale || state.evidence.overview.failed;
    const revisionDrift =
      typeof scheduler.catalogRevision === "number" &&
      typeof scheduler.headRevision === "number" &&
      scheduler.catalogRevision !== scheduler.headRevision;
    const rows = [
      {
        kind:
          overview.monitoringEnabled && schedulerState === "fresh" && !overviewStale
            ? "ok"
            : overview.monitoringEnabled
              ? "warn"
              : "bad",
        label: "Checks",
        detail:
          overview.monitoringEnabled && schedulerState === "fresh" && !overviewStale
            ? "Last cycle " + ago(scheduler.successAt, overview.generatedAt)
            : overview.monitoringEnabled && overviewStale
              ? "Last successful cycle " +
                ago(scheduler.successAt, overview.generatedAt) +
                " · current refresh is stale"
              : overview.monitoringEnabled
                ? "Scheduler is " + schedulerState
                : "Monitoring is off",
      },
      {
        kind: overview.alertsEnabled ? "ok" : "warn",
        label: "Alerts",
        detail: overview.alertsEnabled ? "Operational routing is on" : "Alerts are paused",
      },
      {
        kind:
          running.length === 0
            ? "warn"
            : down > 0
              ? "bad"
              : overviewStale || stale > 0 || unknown > 0 || notHealthy > 0
                ? "warn"
                : "ok",
        label: "Infrastructure",
        detail:
          running.length === 0
            ? "No enabled monitor is running"
            : down > 0
              ? countPhrase(down, "monitor down", "monitors down")
              : overviewStale
                ? "Last successful observation is stale"
                : stale > 0
                  ? countPhrase(stale, "stale check", "stale checks")
                  : unknown > 0
                    ? countPhrase(
                        unknown,
                        "monitor with unknown status",
                        "monitors with unknown status",
                      )
                    : notHealthy > 0
                      ? countPhrase(notHealthy, "monitor not healthy", "monitors not healthy")
                      : countPhrase(
                          running.length,
                          "running monitor current",
                          "running monitors current",
                        ),
      },
      {
        kind: secured.length === 0 ? "" : overviewStale || advisory > 0 ? "warn" : "ok",
        label: "Security feeds",
        detail:
          secured.length === 0
            ? "No vendor security monitor is configured"
            : overviewStale
              ? "Last successful coverage is stale"
              : advisory > 0
                ? countPhrase(
                    advisory,
                    "service lacks fresh advisory coverage",
                    "services lack fresh advisory coverage",
                  )
                : "Vendor advisory feeds are complete",
      },
    ];
    if (state.operator) {
      const activeDelivery = state.deliveries.filter(
        (row) => row && (row.state === "retrying" || row.state === "queued"),
      ).length;
      rows.push({
        kind: !evidenceReady("deliveries")
          ? "warn"
          : activeDelivery === 0 && state.failed.length === 0
            ? "ok"
            : activeDelivery > 0
              ? "bad"
              : "warn",
        label: "Delivery",
        detail: !evidenceReady("deliveries")
          ? evidenceHeld("deliveries")
            ? "Delivery evidence is stale"
            : "Delivery evidence is unavailable"
          : activeDelivery > 0
            ? countPhrase(
                activeDelivery,
                "alert still retrying or queued",
                "alerts still retrying or queued",
              )
            : L.reportedCount(state.failed.length, state.failedCounts.active).total
              ? countPhrase(
                  L.reportedCount(state.failed.length, state.failedCounts.active).total,
                  "terminal failure on record",
                  "terminal failures on record",
                )
              : "No delivery problems in the outbox",
      });
      rows.push({
        kind: !evidenceReady("incidents")
          ? "warn"
          : state.openIncidents.length === 0
            ? "ok"
            : "bad",
        label: "Incidents",
        detail: !evidenceReady("incidents")
          ? evidenceHeld("incidents")
            ? "Incident evidence is stale"
            : "Incident evidence is unavailable"
          : state.openIncidents.length === 0
            ? "Nothing open"
            : countPhrase(
                state.openIncidents.length,
                "incident needs attention",
                "incidents need attention",
              ),
      });
    }
    if (revisionDrift) {
      rows.push({
        kind: "warn",
        label: "Catalog",
        detail:
          "Executed revision " +
          scheduler.catalogRevision +
          " differs from published revision " +
          scheduler.headRevision,
      });
    }
    rows.push({
      kind: overview.recording ? "ok" : "warn",
      label: "History",
      detail: overview.recording ? "Check history is recorded" : "Check history is off",
    });
    return el(
      "section",
      { class: "card" },
      el(
        "header",
        {},
        el("h2", { text: "Posture" }),
        el("span", { class: "small muted", text: "Watchdog assurance" }),
      ),
      el(
        "div",
        { class: "body assurance-list" },
        rows.map((row) =>
          el(
            "button",
            {
              type: "button",
              class: "assurance-row link",
              onclick: () => {
                if (row.label === "Security feeds") navigate("security");
                else if (row.label === "Delivery") navigate("notifications");
                else if (row.label === "Incidents") navigate("incidents");
                else if (
                  row.label === "Checks" ||
                  row.label === "Alerts" ||
                  row.label === "Catalog" ||
                  row.label === "History"
                )
                  navigate("system");
                else navigate("monitors");
              },
            },
            el("span", { class: "pill " + row.kind, text: row.label }),
            el("span", { class: "small", text: row.detail }),
          ),
        ),
      ),
    );
  }

  function coverageSection(overview, monitors) {
    const ranked = monitors
      .slice()
      .sort(
        (left, right) =>
          monitorRank(left) - monitorRank(right) ||
          left.name.localeCompare(right.name, undefined, { numeric: true, sensitivity: "base" }),
      );
    const needing = ranked.filter((monitor) => monitorRank(monitor) < 4);
    const shown = needing.slice(0, 8);
    const counts = L.countSummary(needing.length, shown.length);
    const list = shown.length ? shown : ranked.slice(0, 8);
    return el(
      "section",
      { class: "card" },
      el(
        "header",
        {},
        el("h2", { text: "Infrastructure" }),
        el("span", {
          class: "small muted",
          text: needing.length
            ? counts.label + " monitor" + (needing.length === 1 ? " needs" : "s need") + " review"
            : ranked.length + " running monitor" + (ranked.length === 1 ? "" : "s"),
        }),
      ),
      list.length === 0
        ? el("p", { class: "empty", text: "No enabled monitor is running." })
        : el(
            "div",
            { class: "body coverage-list" },
            list.map((monitor) => {
              const availability = L.availabilityOf(monitor);
              const staleEvidence = state.evidence.overview.stale || state.evidence.overview.failed;
              return el(
                "button",
                {
                  type: "button",
                  class: "coverage-row link",
                  onclick: () => navigate("monitors", monitor.id),
                },
                el("span", {
                  class: "pill " + (staleEvidence ? "warn" : availability.kind),
                  text: staleEvidence ? availability.label + " · stale" : availability.label,
                }),
                el(
                  "span",
                  {},
                  el("strong", { text: monitor.name }),
                  el("span", {
                    class: "small muted",
                    text:
                      " · " +
                      projectName(monitor.projectId) +
                      " · last check " +
                      ago(monitor.lastCheckAt, overview.generatedAt),
                  }),
                ),
                el("span", { class: "telemetry", text: latency(monitor.latencyMs) }),
              );
            }),
          ),
    );
  }

  function attentionQueue(overview, monitors) {
    const items = [];
    const running = monitors.filter((monitor) => monitor.enabled && !monitor.maintenance);
    if (state.operator && evidenceHeld("incidents")) {
      for (const incident of state.openIncidents) {
        items.push(
          L.attentionItem({
            key: "incident:" + incident.id,
            bucket: incident.severity === "critical" ? "incident_critical" : "incident",
            kind: incident.severity === "critical" ? "bad" : "warn",
            title: monitorName(incident.monitorId),
            service: monitorName(incident.monitorId),
            project: projectName(
              ((overview.monitors || []).find((monitor) => monitor.id === incident.monitorId) || {})
                .projectId,
            ),
            detail:
              (incident.severity === "critical" ? "Critical" : "Open") +
              " incident. " +
              (incident.openReason || incident.kind) +
              (typeof incident.ackedAt === "number" ? " Acknowledged." : " Unacknowledged."),
            age: ago(incident.openedAt, overview.generatedAt),
            action: () => navigate("incidents"),
            sort: incident.id,
          }),
        );
      }
    }
    for (const monitor of running) {
      if (monitor.status === "down") {
        items.push(
          L.attentionItem({
            key: "down:" + monitor.id,
            bucket: "down",
            kind: "bad",
            title: monitor.name,
            service: monitor.name,
            project: projectName(monitor.projectId),
            detail:
              "Service is down. Last check " +
              ago(monitor.lastCheckAt, overview.generatedAt) +
              (monitor.errorClass ? ". " + monitor.errorClass : "") +
              ".",
            age: ago(monitor.lastCheckAt, overview.generatedAt),
            action: () => navigate("monitors", monitor.id),
            sort: monitor.id,
          }),
        );
      }
    }
    const scheduler = overview.scheduler || {};
    if (overview.monitoringEnabled && scheduler.state === "stale") {
      items.push(
        L.attentionItem({
          key: "scheduler",
          bucket: "impairment",
          kind: "bad",
          title: "Watchdog scheduler is stale",
          detail: "Last successful cycle " + ago(scheduler.successAt, overview.generatedAt) + ".",
          action: () => navigate("system"),
        }),
      );
    }
    if (!overview.monitoringEnabled) {
      items.push(
        L.attentionItem({
          key: "monitoring",
          bucket: "impairment",
          kind: "warn",
          title: "Monitoring is disabled",
          detail: "Checks are not running on this installation.",
          action: () => navigate("system"),
        }),
      );
    }
    if (!overview.alertsEnabled) {
      items.push(
        L.attentionItem({
          key: "alerts",
          bucket: "impairment",
          kind: "warn",
          title: "Alerting is paused",
          detail: "Failures can still be recorded. Pages are not being sent.",
          action: () => navigate("system"),
        }),
      );
    }
    if (state.operator && !evidenceReady("incidents")) {
      items.push(
        L.attentionItem({
          key: "incidents-missing",
          bucket: "impairment",
          kind: "warn",
          title: evidenceHeld("incidents")
            ? "Incident evidence is stale"
            : "Incident evidence unavailable",
          detail: "An empty or previous list is not proof that nothing is open.",
          action: () => navigate("incidents"),
        }),
      );
    }
    if (state.operator && !evidenceReady("failed")) {
      items.push(
        L.attentionItem({
          key: "delivery-missing",
          bucket: "impairment",
          kind: "warn",
          title: evidenceHeld("failed")
            ? "Delivery evidence is stale"
            : "Delivery evidence unavailable",
          detail: "Failed-alert evidence could not be refreshed.",
          action: () => navigate("notifications"),
        }),
      );
    }
    if (state.evidence.overview.stale) {
      items.push(
        L.attentionItem({
          key: "overview-stale",
          bucket: "stale",
          kind: "warn",
          title: "Monitor evidence is stale",
          detail: "The last successful observation is shown. This is not a current all-clear.",
          action: () => navigate("system"),
        }),
      );
    }
    for (const monitor of running) {
      if (monitor.status === "unknown") {
        items.push(
          L.attentionItem({
            key: "unknown:" + monitor.id,
            bucket: "stale",
            kind: "warn",
            title: monitor.name,
            service: monitor.name,
            project: projectName(monitor.projectId),
            detail: "Status is unknown. Missing evidence is not a healthy result.",
            age: ago(monitor.lastCheckAt, overview.generatedAt),
            action: () => navigate("monitors", monitor.id),
            sort: monitor.id,
          }),
        );
      } else if (monitor.stale && monitor.status !== "down") {
        items.push(
          L.attentionItem({
            key: "stale:" + monitor.id,
            bucket: "stale",
            kind: "warn",
            title: monitor.name,
            service: monitor.name,
            project: projectName(monitor.projectId),
            detail: "No recent check inside its window.",
            age: ago(monitor.lastCheckAt, overview.generatedAt),
            action: () => navigate("monitors", monitor.id),
            sort: monitor.id,
          }),
        );
      }
    }
    for (const monitor of running) {
      if (monitor.status === "degraded" || monitor.status === "misconfigured") {
        items.push(
          L.attentionItem({
            key: "degraded:" + monitor.id,
            bucket: "degraded",
            kind: "warn",
            title: monitor.name,
            service: monitor.name,
            project: projectName(monitor.projectId),
            detail:
              (STATUS[monitor.status] || STATUS.unknown)[1] +
              (monitor.errorClass && monitor.errorClass !== monitor.status
                ? ". " + monitor.errorClass
                : "") +
              ".",
            age: ago(monitor.lastCheckAt, overview.generatedAt),
            action: () => navigate("monitors", monitor.id),
            sort: monitor.id,
          }),
        );
      }
    }
    for (const monitor of running) {
      if (advisoryGap(monitor) && monitor.status !== "down") {
        const coverage = L.coverageOf(monitor.security);
        items.push(
          L.attentionItem({
            key: "security:" + monitor.id,
            bucket: "security",
            kind: "warn",
            title: monitor.name,
            service: monitor.name,
            project: projectName(monitor.projectId),
            detail:
              "Security coverage is " +
              (coverage ? coverage.label.toLowerCase() : "incomplete") +
              ". Availability is " +
              L.availabilityOf(monitor).label.toLowerCase() +
              ".",
            action: () => navigate("security"),
            sort: monitor.id,
          }),
        );
      }
    }
    if (state.operator && evidenceHeld("failed")) {
      for (const alert of state.failed) {
        items.push(
          L.attentionItem({
            key: "failed:" + alert.id,
            bucket: "warning",
            kind: "warn",
            title: monitorName(alert.monitorId),
            service: monitorName(alert.monitorId),
            detail:
              "Delivery failed for " +
              transportName(alert.destination) +
              ": " +
              (typeof alert.lastError === "string" ? alert.lastError : "terminal failure") +
              ".",
            action: () => navigate("notifications"),
            sort: alert.id,
          }),
        );
      }
    }
    return L.dedupeAttention(L.sortAttention(items));
  }

  function exceptionsSection(overview, monitors) {
    const items = attentionQueue(overview, monitors);
    const shown = items.slice(0, 12);
    const counts = L.countSummary(items.length, shown.length);
    if (items.length === 0) {
      const health = operatorHealth(overview, monitors);
      return el(
        "section",
        { class: "card" },
        el("header", {}, el("h2", { text: "Needs attention" })),
        el("p", {
          class: "empty",
          text:
            health.kind === "ok"
              ? state.operator
                ? "Nothing needs attention. Infrastructure, scheduler, incidents, and delivery evidence are current."
                : "Nothing in the read-only monitor view needs attention. Incident and delivery evidence need the operator token."
              : health.text,
        }),
      );
    }
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: "Needs attention (" + counts.label + ")" })),
      el(
        "div",
        { class: "body attention-list" },
        shown.map((item) =>
          el(
            "button",
            {
              type: "button",
              class: "attention-row link " + item.kind,
              onclick: item.action,
            },
            el("span", {
              class: "pill " + item.kind,
              text: L.attentionLabel(item),
            }),
            el(
              "span",
              {},
              el("strong", { text: item.title }),
              el("div", {
                class: "small muted",
                text:
                  (item.project ? item.project + " · " : "") +
                  item.detail +
                  (item.age ? " · " + item.age : ""),
              }),
            ),
            el("span", { class: "small", text: "Investigate" }),
          ),
        ),
      ),
    );
  }

  function securityNote(security) {
    if (security.errorCode) {
      return (
        "Watchdog could not finish the vendor check (" +
        security.errorCode +
        "). This is a feed problem, not a vulnerable release."
      );
    }
    if (security.advisoriesStale && security.releasesStale) {
      return "Both the advisory feed and the release feed are stale.";
    }
    if (security.advisoriesStale) return "The advisory feed is stale. The release feed is current.";
    if (security.releasesStale) return "The release feed is stale. The advisory feed is current.";
    if (security.coverage !== "complete") {
      return (
        "Coverage is " + security.coverage + ". An incomplete feed is not a clean bill of health."
      );
    }
    return "Advisory and release feeds are complete and current.";
  }

  function securityMonitorsCard(overview) {
    const columns = [
      ["Service", ""],
      ["Availability", ""],
      ["Coverage", ""],
      ["Advisories", "num wide"],
      ["Releases", "num wide"],
      ["Last success", "num wide"],
      ["Evidence", ""],
    ];
    const rows = [];
    for (const monitor of overview.monitors) {
      if (!monitor.security) continue;
      const sec = monitor.security;
      const availability = L.availabilityOf(monitor);
      const coverage = L.coverageOf(sec);
      rows.push(
        tableRow(columns, [
          el("button", {
            type: "button",
            class: "link",
            text: monitor.name,
            onclick: () => navigate("monitors", monitor.id),
          }),
          el("span", { class: "pill " + availability.kind, text: availability.label }),
          el("span", {
            class: "pill " + ((coverage && coverage.kind) || ""),
            text: (coverage && coverage.label) || "Unknown",
          }),
          L.feedStateLabel(sec.advisoriesState) +
            " · " +
            ago(sec.advisoriesCheckedAt, overview.generatedAt),
          L.feedStateLabel(sec.releasesState) +
            " · " +
            ago(sec.releasesCheckedAt, overview.generatedAt),
          ago(sec.succeededAt, overview.generatedAt),
          el("span", {
            class: "small evidence-copy",
            text: (coverage && coverage.detail) || securityNote(sec),
          }),
        ]),
      );
    }
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: "Vendor security" })),
      el("p", {
        class: "small muted body-pad",
        text: "Service availability and advisory coverage are separate. An incomplete feed is not a clean bill of health, and a feed outage does not mean the service is down.",
      }),
      rows.length === 0
        ? el("p", { class: "empty", text: "No vendor security monitor is configured." })
        : table(columns, rows),
    );
  }

  function systemExtras(now) {
    if (!state.operator) return null;
    const system = state.system;
    if (!system)
      return el("p", { class: "muted", text: "Loading transport and heartbeat details\u2026" });
    const projects = L.transportProjects(system.transports);
    const diagnostics = (system.diagnostics && system.diagnostics.monitors) || [];
    const hearts = diagnostics.filter((monitor) => monitor.heartbeat);
    const transportColumns = [
      ["Project", ""],
      ["Channel", ""],
      ["Readiness", ""],
      ["Message evidence", "wide"],
      ["Push evidence", "wide"],
    ];
    const transportRows = [];
    for (const project of projects) {
      if (project.channels.length === 0) {
        transportRows.push(
          tableRow(transportColumns, [
            projectName(project.projectId) || project.projectId,
            "—",
            el("span", {
              class: "pill",
              text:
                project.contract === "health" ? project.sampleStatus || "Unknown" : "No history",
            }),
            project.contract === "health"
              ? "Transport health has not been sampled."
              : "No historical outbox row is stored for this project.",
            "Device delivery is not observable from this view.",
          ]),
        );
      }
      for (const channel of project.channels) {
        transportRows.push(
          tableRow(transportColumns, [
            projectName(project.projectId) || project.projectId,
            transportName(channel.name),
            el("span", {
              class: "pill " + L.healthKind(channel.health),
              text: L.healthLabel(channel.health),
            }),
            channel.lastMessageAt
              ? "Last accepted message " + ago(channel.lastMessageAt, now)
              : channel.messageState
                ? L.stageLabel(channel.messageState)
                : channel.historicalState
                  ? L.outboxLabel(channel.historicalState)
                  : "No application-message evidence",
            channel.lastPushAt
              ? "Last accepted push trigger " + ago(channel.lastPushAt, now)
              : channel.pushState
                ? L.stageLabel(channel.pushState)
                : "No push-trigger evidence. Relay acceptance is not device delivery.",
          ]),
        );
      }
    }
    return el(
      "div",
      {},
      system.error ? notice("warn", system.error) : null,
      el(
        "section",
        { class: "card" },
        el("header", {}, el("h2", { text: "Transports" })),
        el("p", {
          class: "small muted body-pad",
          text: "Current transport readiness, historical relay acceptance, and device delivery are separate. A relay-accepted message is not proof that a phone displayed it.",
        }),
        transportRows.length === 0
          ? el("p", { class: "empty", text: "No transport evidence is stored." })
          : table(transportColumns, transportRows),
      ),
      el(
        "section",
        { class: "card" },
        el("header", {}, el("h2", { text: "Heartbeats" })),
        hearts.length === 0
          ? el("p", { class: "empty", text: "No signed heartbeat monitor is enabled." })
          : table(
              [
                ["Monitor", ""],
                ["Last heartbeat", "num"],
                ["Progress changed", "num"],
                ["Freshness", ""],
              ],
              hearts.map((monitor) => {
                const beat = monitor.heartbeat || {};
                const received = beat.receivedAt;
                const progress = beat.progressChangedAt;
                const staleAfter = (beat.staleAfterSeconds || 0) * 1000;
                const stale =
                  typeof received === "number" && staleAfter > 0 && now - received > staleAfter;
                const fresh = typeof received === "number" && !stale;
                const label = !fresh
                  ? typeof received === "number"
                    ? "Stale"
                    : "Unknown"
                  : beat.idle
                    ? "Idle, healthy"
                    : "Fresh";
                return tableRow(
                  [
                    ["Monitor", ""],
                    ["Last heartbeat", "num"],
                    ["Progress changed", "num"],
                    ["Freshness", ""],
                  ],
                  [
                    monitor.id,
                    typeof received === "number" ? ago(received, now) : "Not received yet",
                    typeof progress === "number" ? ago(progress, now) : "No progress recorded",
                    el("span", {
                      class: "pill " + (stale ? "warn" : fresh ? "ok" : ""),
                      text: label,
                    }),
                  ],
                );
              }),
            ),
      ),
    );
  }

  function systemPanel(overview) {
    const now = overview.generatedAt;
    const scheduler = overview.scheduler || {};
    const columns = [
      ["Signal", ""],
      ["State", ""],
      ["Evidence", ""],
    ];
    const rows = [
      tableRow(columns, [
        "Scheduler",
        el("span", {
          class:
            "pill " +
            ((scheduler.state || "uninitialized") === "fresh"
              ? "ok"
              : scheduler.state === "stale"
                ? "bad"
                : "warn"),
          text:
            scheduler.state === "fresh"
              ? "Fresh"
              : scheduler.state === "stale"
                ? "Stale"
                : scheduler.state === "uninitialized"
                  ? "Not started"
                  : scheduler.state || "Unknown",
        }),
        "Last success " + ago(scheduler.successAt, now),
      ]),
      tableRow(columns, [
        "Monitoring",
        el("span", {
          class: "pill " + (overview.monitoringEnabled ? "ok" : "warn"),
          text: overview.monitoringEnabled ? "Enabled" : "Disabled",
        }),
        overview.monitoringEnabled ? "Checks are scheduled" : "Checks are not running",
      ]),
      tableRow(columns, [
        "Alerting",
        el("span", {
          class: "pill " + (overview.alertsEnabled ? "ok" : "warn"),
          text: overview.alertsEnabled ? "Enabled" : "Paused",
        }),
        overview.alertsEnabled ? "Operational routing is on" : "Pages are not being sent",
      ]),
      tableRow(columns, [
        "History",
        el("span", {
          class: "pill " + (overview.recording ? "ok" : "warn"),
          text: overview.recording ? "Recording" : "Off",
        }),
        overview.recording ? "Check history is stored" : "CHECK_HISTORY is false",
      ]),
      tableRow(columns, [
        "Catalog",
        el("span", {
          class:
            "pill " +
            (typeof scheduler.catalogRevision === "number" &&
            typeof scheduler.headRevision === "number" &&
            scheduler.catalogRevision !== scheduler.headRevision
              ? "warn"
              : ""),
          text:
            typeof scheduler.catalogRevision === "number"
              ? "Revision " + scheduler.catalogRevision
              : "Unknown",
        }),
        typeof scheduler.headRevision === "number"
          ? "Published revision " + scheduler.headRevision
          : "No published catalog revision",
      ]),
    ];
    return el(
      "div",
      {},
      el(
        "section",
        { class: "card" },
        el("header", {}, el("h2", { text: "Watchdog diagnostics" })),
        table(columns, rows),
        scheduler.error
          ? el("p", {
              class: "small muted body-pad",
              text: "Last scheduler error: " + scheduler.error,
            })
          : null,
        el("p", {
          class: "small muted body-pad",
          text: "Dashboard data generated " + clock(now) + ".",
        }),
        document.watchdogCsp && document.watchdogCsp.length
          ? el("p", {
              class: "small muted body-pad",
              text:
                document.watchdogCsp.length +
                " content-security-policy violation" +
                (document.watchdogCsp.length === 1 ? "" : "s") +
                " recorded in this session. Directives: " +
                document.watchdogCsp.map((item) => item.directive).join(", ") +
                ".",
            })
          : el("p", {
              class: "small muted body-pad",
              text: "No content-security-policy violation has been recorded in this session.",
            }),
      ),
      systemExtras(now),
    );
  }

  function monitorsCard(overview) {
    const rows = [];
    for (const project of overview.projects) {
      const monitors = overview.monitors
        .filter((monitor) => monitor.projectId === project.id && monitorMatches(monitor))
        .sort(
          (left, right) =>
            monitorRank(left) - monitorRank(right) ||
            left.name.localeCompare(right.name, undefined, { numeric: true, sensitivity: "base" }),
        );
      if (monitors.length === 0) continue;
      rows.push(
        el(
          "tr",
          { class: "group" },
          el("td", { colspan: MONITOR_COLUMNS.length }, el("h3", { text: project.name })),
        ),
      );
      for (const monitor of monitors) rows.push(...monitorRows(monitor, overview.generatedAt));
    }
    return el(
      "section",
      { class: "card" },
      el(
        "header",
        {},
        el("h2", { class: "grow", text: "Monitors" }),
        overview.recording
          ? null
          : el("span", {
              class: "small muted",
              text: "Check history is off (CHECK_HISTORY=false).",
            }),
      ),
      el("div", { class: "body filter-row" }, monitorFilterChips()),
      el(
        "div",
        { class: "body filter-row" },
        el(
          "label",
          { class: "grow" },
          "Search",
          el("input", {
            type: "search",
            "data-key": "monitor-filter",
            value: state.monitorFilter,
            placeholder: "Name, id, kind, or project",
            oninput: (event) => {
              state.monitorFilter = event.target.value;
              const params = new URLSearchParams();
              if (state.monitorFilterKind !== "all") params.set("state", state.monitorFilterKind);
              if (state.monitorProject) params.set("project", state.monitorProject);
              if (state.monitorFilter) params.set("q", state.monitorFilter);
              const query = params.toString();
              location.hash = "monitors" + (query ? "?" + query : "");
            },
          }),
        ),
        el(
          "label",
          {},
          "Project",
          el(
            "select",
            {
              "data-key": "monitor-project",
              onchange: (event) => {
                state.monitorProject = event.target.value;
                const params = new URLSearchParams();
                if (state.monitorFilterKind !== "all") params.set("state", state.monitorFilterKind);
                if (state.monitorProject) params.set("project", state.monitorProject);
                if (state.monitorFilter) params.set("q", state.monitorFilter);
                const query = params.toString();
                location.hash = "monitors" + (query ? "?" + query : "");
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
          ),
        ),
      ),
      el("p", {
        class: "small muted",
        text:
          overview.monitors.filter(monitorMatches).length +
          " of " +
          overview.monitors.length +
          " monitors",
      }),
      rows.length === 0
        ? el("p", { class: "empty", text: "No monitor matches this filter." })
        : table(MONITOR_COLUMNS, rows),
    );
  }

  function incidentView(incident, now) {
    const minutes = state.silence[incident.id] || SILENCE_CHOICES[0][0];
    const live = ((state.overview && state.overview.monitors) || []).find(
      (monitor) => monitor.id === incident.monitorId,
    );
    const availability = live ? L.availabilityOf(live) : null;
    const select = el(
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
    );
    const silenced = typeof incident.silencedUntil === "number" && incident.silencedUntil > now;
    const id = encodeURIComponent(incident.id);
    return el(
      "div",
      { class: "incident" },
      el(
        "div",
        { class: "row" },
        el("span", {
          class: "pill " + (SEVERITY[incident.severity] || ""),
          text: incident.severity,
        }),
        el("button", {
          type: "button",
          class: "link",
          text: monitorName(incident.monitorId),
          onclick: () => navigate("monitors", incident.monitorId),
        }),
        el("span", {
          class: "muted small",
          text:
            (incident.kind ? incident.kind.replace(/_/g, " ") : "incident") +
            ", open for " +
            duration(now - incident.openedAt),
        }),
        availability
          ? el("span", {
              class: "pill " + availability.kind,
              text: "Service " + availability.label.toLowerCase(),
            })
          : null,
        live && live.status === "healthy"
          ? el("span", {
              class: "small muted",
              text: "The monitor has recovered. The incident stays open until it is closed.",
            })
          : null,
        el("span", {
          class: "pill " + (typeof incident.ackedAt === "number" ? "ok" : "warn"),
          text: typeof incident.ackedAt === "number" ? "Acknowledged" : "Unacknowledged",
        }),
        silenced
          ? el("span", {
              class: "pill info",
              text: "Silenced until " + clock(incident.silencedUntil),
            })
          : null,
      ),
      el("p", { text: incident.openReason || incident.kind }),
      el("p", {
        class: "small muted",
        text:
          "Error class: " +
          (incident.errorClass || "not stored on the check that opened this incident") +
          ". Opened " +
          clock(incident.openedAt) +
          ". " +
          countPhrase(incident.reminderCount, "reminder sent", "reminders sent") +
          ".",
      }),
      el(
        "ol",
        { class: "small muted" },
        el("li", { text: "Opened " + clock(incident.openedAt) }),
        typeof incident.ackedAt === "number"
          ? el("li", { text: "Acknowledged " + clock(incident.ackedAt) })
          : el("li", { text: "Not acknowledged" }),
        silenced
          ? el("li", { text: "Silenced until " + clock(incident.silencedUntil) })
          : el("li", { text: "Not silenced" }),
      ),
      typeof incident.ackedAt !== "number"
        ? el("p", {
            class: "small muted",
            text: "Acknowledgement stops reminders and does not resume a monitor.",
          })
        : null,
      deliveryLines(incident.id),
      el(
        "div",
        { class: "row" },
        el("button", {
          type: "button",
          "data-key": "ack:" + incident.id,
          text: "Acknowledge",
          disabled: state.acting || typeof incident.ackedAt === "number",
          onclick: () =>
            act(
              "Acknowledge",
              "Incident acknowledged. Its reminders have stopped.",
              "/v1/incidents/" + id + "/ack",
            ),
        }),
        select,
        el("button", {
          type: "button",
          "data-key": "silence:" + incident.id,
          text: "Silence",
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

  function deliveryLines(incidentId) {
    const rows = state.deliveries.filter((row) => row.incidentId === incidentId);
    if (rows.length === 0) return null;
    return el(
      "div",
      { class: "chip-row" },
      rows.map((row) =>
        el("span", {
          class: "pill " + deliveryRowKind(row),
          text: row.destination + ": " + deliveryWords(row.words, row.state),
        }),
      ),
    );
  }

  function timelineCard(now) {
    const incidents = state.openIncidents.concat(state.closedIncidents);
    const range = state.timelineRange || L.preferredTimelineRange(incidents, now);
    const span = L.timelineSpan(range);
    const start = now - span;
    const names = [];
    const monitors = (state.overview && state.overview.monitors) || [];
    for (const monitor of monitors) {
      if (names.indexOf(monitor.name) === -1) names.push(monitor.name);
    }
    for (const incident of incidents) {
      const name = monitorName(incident.monitorId);
      if (names.indexOf(name) === -1) names.push(name);
    }
    if (names.length === 0) return null;
    const width = 960;
    const label = 210;
    const rowHeight = 32;
    const axis = 28;
    const height = names.length * rowHeight + axis;
    const marks = [
      svgEl("line", {
        x1: String(label),
        y1: String(height - axis + 8),
        x2: String(width),
        y2: String(height - axis + 8),
        stroke: "var(--border-strong)",
      }),
      svgEl(
        "text",
        { x: String(label), y: String(height - 6), class: "axis", "font-size": "12" },
        utcDate(start),
      ),
      svgEl(
        "text",
        {
          x: String(label + (width - label) / 2),
          y: String(height - 6),
          class: "axis",
          "font-size": "12",
        },
        utcDate(start + span / 2),
      ),
      svgEl(
        "text",
        { x: String(width - 72), y: String(height - 6), class: "axis", "font-size": "12" },
        "Today",
      ),
    ];
    names.forEach((name, index) => {
      const shown = name.length > 34 ? name.slice(0, 33) + "\u2026" : name;
      marks.push(
        svgEl(
          "text",
          { x: "0", y: String(index * rowHeight + 20), class: "axis", "font-size": "12" },
          shown,
          svgEl("title", {}, name),
        ),
      );
      marks.push(
        svgEl("line", {
          x1: String(label),
          y1: String(index * rowHeight + rowHeight),
          x2: String(width),
          y2: String(index * rowHeight + rowHeight),
          stroke: "var(--border)",
        }),
      );
    });
    const spans = [];
    for (const incident of incidents) {
      const end = typeof incident.closedAt === "number" ? incident.closedAt : now;
      if (end < start || incident.openedAt > now) continue;
      const opened = Math.max(incident.openedAt, start);
      const x = label + ((opened - start) / span) * (width - label);
      const trueWidth = ((Math.min(end, now) - opened) / span) * (width - label);
      const enlarged = trueWidth < 10;
      const bar = Math.max(trueWidth, 10);
      const lane = names.indexOf(monitorName(incident.monitorId));
      if (lane < 0) continue;
      const open = incident.status === "open";
      const summary =
        monitorName(incident.monitorId) +
        " · " +
        (open ? "open" : "closed") +
        " · " +
        duration(end - incident.openedAt) +
        (enlarged ? " · marker enlarged for visibility" : "");
      spans.push(summary);
      marks.push(
        svgEl(
          "rect",
          {
            x: x.toFixed(1),
            y: lane * rowHeight + 8,
            width: bar.toFixed(1),
            height: 16,
            fill: open ? "var(--bad)" : "var(--none)",
            stroke: enlarged ? "var(--text)" : "none",
            "stroke-width": enlarged ? "1" : "0",
            tabindex: "0",
            role: "img",
            "aria-label": summary,
          },
          svgEl("title", {}, summary),
        ),
      );
    }
    return el(
      "section",
      { class: "card" },
      el(
        "header",
        {},
        el("h2", { class: "grow", text: "Incident timeline" }),
        el(
          "div",
          { class: "chip-row", role: "group", "aria-label": "Timeline range" },
          [
            ["24h", "24 hours"],
            ["7d", "7 days"],
            ["30d", "30 days"],
          ].map(([id, label]) =>
            el("button", {
              type: "button",
              class: "chip" + (range === id ? " active" : ""),
              "aria-pressed": range === id ? "true" : "false",
              "data-key": "timeline:" + id,
              text: label,
              onclick: () => {
                state.timelineRange = id;
                render();
              },
            }),
          ),
        ),
      ),
      el(
        "div",
        { class: "body timeline" },
        svgEl(
          "svg",
          {
            class: "chart",
            viewBox: "0 0 " + width + " " + height,
            role: "img",
            "aria-label":
              "Incidents over the last " +
              range +
              ", one lane per monitor. Open incidents are marked in the outage colour.",
          },
          marks,
        ),
        el("p", {
          class: "small muted",
          text:
            incidents.length === 0
              ? "Last " +
                range +
                ". No incident is stored in this window. Empty lanes are not drawn as failures."
              : "Last " +
                range +
                ". A red bar is still open. A gray bar has closed. Bars shorter than 10 px are enlarged for visibility and do not represent a longer duration. Missing intervals are not drawn as failures.",
        }),
        spans.length
          ? el(
              "ul",
              { class: "timeline-spans" },
              spans.map((text) => el("li", { text: text })),
            )
          : null,
      ),
    );
  }

  function transportName(value) {
    const found = TRANSPORTS.find(([id]) => id === value);
    if (found) return found[1];
    if (value === "nostr") return "Nostr";
    if (value === "marmot") return "Marmot group";
    return value || "destination";
  }

  function deliveryRowKind(row) {
    const stateName = row.state || "";
    if (stateName === "retrying" || stateName === "queued") return "bad";
    if (stateName === "failed" || stateName === "dead_letter") return "bad";
    if (stateName === "relay_accepted") return "info";
    return "warn";
  }

  function deliveryVisible(row) {
    const filter = state.deliveryFilter;
    const kind = deliveryRowKind(row);
    if (filter === "all") return true;
    if (filter === "problem") return kind === "bad";
    if (filter === "accepted") return kind === "info";
    return true;
  }

  function deliveryCard() {
    const failedIds = {};
    const seen = {};
    for (const alert of state.failed) failedIds[alert.id] = alert;
    for (const row of state.deliveries) seen[row.id] = true;
    const orphans = (state.deliveryFilter === "dismissed" ? state.dismissed : state.failed)
      .filter((alert) => state.deliveryFilter === "dismissed" || !seen[alert.id])
      .map((alert) => ({
        id: alert.id,
        monitorId: alert.monitorId,
        destination: alert.destination,
        state: state.deliveryFilter === "dismissed" ? "dismissed" : "failed",
        words: ["failed"],
        updatedAt: alert.updatedAt || 0,
        lastError: alert.lastError || "",
        attemptCount: alert.attemptCount || 0,
        incidentId: alert.incidentId || "",
      }));
    const sorted = (
      state.deliveryFilter === "dismissed" ? orphans : state.deliveries.concat(orphans)
    )
      .filter((row) => state.deliveryFilter === "dismissed" || deliveryVisible(row))
      .sort((left, right) => (right.updatedAt || 0) - (left.updatedAt || 0));
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: "Delivery" })),
      el(
        "div",
        { class: "body filter-row" },
        el(
          "div",
          { class: "chip-row", role: "group", "aria-label": "Filter deliveries" },
          [
            ["all", "All"],
            ["problem", "Needs attention"],
            ["accepted", "Accepted by relay"],
            ["dismissed", "Dismissed"],
          ].map(([id, label]) =>
            el("button", {
              type: "button",
              class: "chip" + (state.deliveryFilter === id ? " active" : ""),
              "aria-pressed": state.deliveryFilter === id ? "true" : "false",
              text: label,
              onclick: () => {
                state.deliveryFilter = id;
                render();
              },
            }),
          ),
        ),
      ),
      el("p", {
        class: "small muted body-pad",
        text: "Each row is a stored outbox attempt. Application-message and push evidence are listed separately. Relay acceptance is not phone delivery, and an unobservable push outcome is not a displayed notification.",
      }),
      state.deliveries.length >= 40 || sorted.length
        ? el("p", {
            class: "small muted body-pad",
            text:
              state.deliveries.length >= 40
                ? "Showing the latest " + state.deliveries.length + " stored attempts."
                : sorted.length + " attempt" + (sorted.length === 1 ? "" : "s") + " in this view.",
          })
        : null,
      el(
        "div",
        { class: "row" },
        el("button", {
          type: "button",
          text: "Dismiss failures older than 7 days",
          disabled: state.acting,
          onclick: () => {
            const cutoff = Date.now() - 7 * 86400000;
            const older = state.failed.filter((alert) => (alert.updatedAt || 0) <= cutoff);
            askConfirm(
              "Dismiss old failures",
              older.length +
                " failure" +
                (older.length === 1 ? "" : "s") +
                " older than 7 days leave the badge. They stay under Dismissed and can be restored.",
              "Dismiss old failures",
              async () => {
                const ids = older.map((alert) => alert.id);
                const done = await act(
                  "Dismiss",
                  "Old failures dismissed.",
                  "/v1/outbox/failed/dismiss",
                  { olderThanDays: 7 },
                );
                if (done) state.undoIds = ids;
              },
            );
          },
        }),
        el("button", {
          type: "button",
          text: "Dismiss selected",
          disabled: state.acting,
          onclick: () => {
            const ids = Object.keys(state.dismissPick).filter((id) => state.dismissPick[id]);
            if (ids.length === 0) return;
            askConfirm(
              "Dismiss selected failures",
              ids.length +
                " selected failure" +
                (ids.length === 1 ? "" : "s") +
                " leave the badge. They stay under Dismissed and can be restored.",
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
          },
        }),
      ),
      sorted.length === 0
        ? el("p", { class: "empty", text: "No delivery is stored in the outbox." })
        : table(
            [
              ["", ""],
              ["Updated", "num"],
              ["Monitor", ""],
              ["Transport", ""],
              ["Outbox", ""],
              ["Message", "wide"],
              ["Push", "wide"],
              ["Outcome", ""],
              ["Details", ""],
              ["Actions", ""],
            ],
            sorted.flatMap((row) => {
              const failed = failedIds[row.id];
              const reason = row.lastError || (failed && failed.lastError) || "";
              const stage = L.deliveryStage(row.state, row.messageState, row.pushState);
              const open = Boolean(state.expandedDelivery[row.id]);
              const rows = [
                tableRow(
                  [
                    ["", ""],
                    ["Updated", "num"],
                    ["Monitor", ""],
                    ["Transport", ""],
                    ["Outbox", ""],
                    ["Message", "wide"],
                    ["Push", "wide"],
                    ["Outcome", ""],
                    ["Details", ""],
                    ["Actions", ""],
                  ],
                  [
                    row.state === "failed"
                      ? el("input", {
                          type: "checkbox",
                          "aria-label": "Select " + monitorName(row.monitorId),
                          checked: state.dismissPick[row.id] ? true : false,
                          onchange: (event) => {
                            state.dismissPick[row.id] = event.target.checked;
                          },
                        })
                      : "",
                    row.updatedAt ? clock(row.updatedAt) : "\u2014",
                    [
                      el("button", {
                        type: "button",
                        class: "link",
                        text: monitorName(row.monitorId),
                        onclick: () => navigate("monitors", row.monitorId),
                      }),
                      el("div", {
                        class: "small muted",
                        text:
                          (monitorProject(row.monitorId) || "Unknown project") +
                          (row.incidentId ? " · incident" : ""),
                      }),
                    ],
                    transportName(row.destination),
                    el("span", {
                      class: "pill " + deliveryRowKind(row),
                      text: stage.outboxLabel,
                    }),
                    stage.messageLabel,
                    stage.pushLabel,
                    stage.relayAccepted ? "Accepted by relay" : stage.outboxLabel,
                    el("button", {
                      type: "button",
                      class: "link",
                      "aria-expanded": open ? "true" : "false",
                      text: open ? "Hide details" : "Details",
                      onclick: () => {
                        state.expandedDelivery[row.id] = !open;
                        render();
                      },
                    }),
                    row.state === "dismissed"
                      ? el("button", {
                          type: "button",
                          "data-key": "restore:" + row.id,
                          text: "Restore",
                          disabled: state.acting,
                          onclick: () =>
                            act(
                              "Restore",
                              "The failure is back in Needs attention.",
                              "/v1/outbox/" + encodeURIComponent(row.id) + "/restore",
                            ),
                        })
                      : failedIds[row.id]
                        ? el(
                            "div",
                            { class: "row" },
                            el("button", {
                              type: "button",
                              "data-key": "retry:" + row.id,
                              text: "Retry",
                              disabled: state.acting,
                              onclick: () =>
                                act(
                                  "Retry",
                                  "Alert queued again. It returns to this list if delivery fails again.",
                                  "/v1/outbox/" + encodeURIComponent(row.id) + "/retry",
                                ),
                            }),
                            el("button", {
                              type: "button",
                              "data-key": "dismiss:" + row.id,
                              text: "Dismiss",
                              disabled: state.acting,
                              onclick: () =>
                                act(
                                  "Dismiss",
                                  "Dismissed. It stays under Dismissed and is removed 30 days after it failed.",
                                  "/v1/outbox/" + encodeURIComponent(row.id) + "/ack",
                                ),
                            }),
                          )
                        : "\u2014",
                  ],
                ),
              ];
              if (open) {
                rows.push(
                  el(
                    "tr",
                    { class: "detail" },
                    el(
                      "td",
                      { colspan: "10" },
                      el("p", {
                        class: "small",
                        text:
                          "Outbox " +
                          stage.outboxLabel +
                          ". Message " +
                          stage.messageLabel +
                          ". Push " +
                          stage.pushLabel +
                          ". " +
                          stage.deviceLabel +
                          (reason ? ". " + explain(reason) : "") +
                          ". Raw states: outbox " +
                          (row.state || "unknown") +
                          ", message " +
                          (row.messageState || "none") +
                          ", push " +
                          (row.pushState || "none") +
                          ".",
                      }),
                    ),
                  ),
                );
              }
              return rows;
            }),
            "delivery",
          ),
    );
  }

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

  function incidentFilterChips() {
    return el(
      "div",
      { class: "chip-row", role: "group", "aria-label": "Filter incidents" },
      INCIDENT_QUICK_FILTERS.map(([id, label]) =>
        el("button", {
          type: "button",
          class: "chip" + (state.incidentFilter === id ? " active" : ""),
          "aria-pressed": state.incidentFilter === id ? "true" : "false",
          "data-key": "incident-chip:" + id,
          text: label,
          onclick: () => {
            state.incidentFilter = id;
            render();
          },
        }),
      ),
    );
  }

  function incidentsTabIntro(now) {
    const open = state.openIncidents.length;
    const critical = state.openIncidents.filter((item) => item.severity === "critical").length;
    const unacked = state.openIncidents.filter((item) => typeof item.ackedAt !== "number").length;
    const silenced = state.openIncidents.filter(
      (item) => typeof item.silencedUntil === "number" && item.silencedUntil > now,
    ).length;
    let kind = "ok";
    let text = "No incident is open.";
    if (open > 0) {
      kind = critical > 0 ? "bad" : "warn";
      text =
        open +
        " open incident" +
        (open === 1 ? "" : "s") +
        (critical ? ", " + critical + " critical" : "") +
        (unacked ? ", " + unacked + " unacknowledged" : "") +
        (silenced ? ", " + silenced + " silenced" : "") +
        ".";
    }
    return el("div", { class: "banner " + kind, role: "status", text });
  }

  function openIncidentsCard(now) {
    const filtered = state.openIncidents
      .filter((incident) => incidentMatches(incident, now))
      .slice()
      .sort((left, right) => {
        const rank = (incident) =>
          (incident.severity === "critical" ? 0 : 2) +
          (typeof incident.ackedAt === "number" ? 1 : 0);
        return rank(left) - rank(right) || left.openedAt - right.openedAt;
      });
    function bucket(title, items) {
      if (items.length === 0) return null;
      return el(
        "div",
        {},
        el("h3", { class: "body-pad", text: title + " (" + items.length + ")" }),
        el(
          "div",
          { class: "body incident-list" },
          items.map((incident) => incidentView(incident, now)),
        ),
      );
    }
    const silenced = filtered.filter(
      (incident) => typeof incident.silencedUntil === "number" && incident.silencedUntil > now,
    );
    const acknowledged = filtered.filter(
      (incident) =>
        typeof incident.ackedAt === "number" &&
        !(typeof incident.silencedUntil === "number" && incident.silencedUntil > now),
    );
    const active = filtered.filter(
      (incident) =>
        typeof incident.ackedAt !== "number" &&
        !(typeof incident.silencedUntil === "number" && incident.silencedUntil > now),
    );
    if (state.openIncidents.length === 0) {
      return evidenceReady("incidents")
        ? null
        : el(
            "section",
            { class: "card" },
            el("header", {}, el("h2", { text: "Open incidents" })),
            el("p", {
              class: "empty",
              text: "Incident evidence is unavailable or stale. An empty list is not proof that nothing is open.",
            }),
          );
    }
    return el(
      "section",
      { class: "card" },
      el(
        "header",
        {},
        el("h2", {
          class: "grow",
          text:
            filtered.length === state.openIncidents.length
              ? "Open incidents (" + state.openIncidents.length + ")"
              : "Open incidents (" + filtered.length + " of " + state.openIncidents.length + ")",
        }),
      ),
      el("div", { class: "body filter-row" }, incidentFilterChips()),
      filtered.length === 0
        ? el("p", {
            class: "empty",
            text: "No open incident matches this filter.",
          })
        : el(
            "div",
            {},
            bucket("Needs action", active),
            bucket("Acknowledged", acknowledged),
            bucket("Silenced", silenced),
          ),
    );
  }

  function closedIncidentsCard() {
    if (state.closedIncidents.length === 0) {
      return el(
        "section",
        { class: "card" },
        el("header", {}, el("h2", { text: "Recent incidents" })),
        el("p", {
          class: "empty",
          text: evidenceReady("incidents")
            ? "No closed incident is stored in the recorded history."
            : "Closed-incident evidence is unavailable or stale.",
        }),
      );
    }
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: "Recent incidents" })),
      table(
        INCIDENT_COLUMNS,
        state.closedIncidents.map((incident) =>
          tableRow(INCIDENT_COLUMNS, [
            el("button", {
              type: "button",
              class: "link",
              text: monitorName(incident.monitorId),
              onclick: () => navigate("monitors", incident.monitorId),
            }),
            el("span", {
              class: "pill " + (SEVERITY[incident.severity] || ""),
              text: incident.severity,
            }),
            clock(incident.openedAt),
            typeof incident.durationMs === "number" ? duration(incident.durationMs) : "\u2014",
            incident.closeReason || "",
          ]),
        ),
      ),
    );
  }

  function testCard(overview) {
    const project = el(
      "select",
      {
        "data-key": "test-project",
        onchange: (event) => {
          state.test.projectId = event.target.value;
        },
      },
      overview.projects.map((item) =>
        el("option", {
          value: item.id,
          selected: item.id === state.test.projectId,
          text: item.name,
        }),
      ),
    );
    const transport = el(
      "select",
      {
        "data-key": "test-transport",
        onchange: (event) => {
          state.test.transport = event.target.value;
        },
      },
      TRANSPORTS.map(([value, label]) =>
        el("option", { value, selected: value === state.test.transport, text: label }),
      ),
    );
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: "Send a test alert" })),
      el("p", {
        class: "small muted",
        text: "A failed test does not start ordinary checks and does not change the catalog.",
      }),
      el(
        "div",
        { class: "body" },
        state.test.result ? notice(state.test.result[0], state.test.result[1]) : null,
        el(
          "form",
          {
            class: "form",
            onsubmit: (event) => {
              event.preventDefault();
              sendTest();
            },
          },
          el("label", {}, "Project", project),
          el("label", {}, "Send through", transport),
          el("button", {
            class: "primary",
            type: "submit",
            "data-key": "test-send",
            text: "Send test alert",
          }),
        ),
      ),
    );
  }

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

  async function loadAlertReadiness() {
    const projects = alertProjects();
    const next = {};
    for (const project of projects) {
      try {
        const result = await api(
          "/v1/operator/onboarding?project=" + encodeURIComponent(project.id),
        );
        if (result.ok) next[project.id] = result.data;
      } catch {
        /* The alerts card says readiness could not be read. */
      }
    }
    state.alertReady = next;
  }

  async function loadManage() {
    try {
      const [catalog, revisions, credentials] = await Promise.all([
        api("/v1/operator/catalog"),
        api("/v1/operator/revisions"),
        api("/v1/operator/credentials"),
      ]);
      if (catalog.ok && typeof catalog.data.revision === "number") {
        state.manage.revision = catalog.data.revision;
        state.manage.error = "";
        if (typeof catalog.data.document === "string" && catalog.data.document) {
          try {
            state.manage.layer = JSON.parse(catalog.data.document);
          } catch {
            state.manage.layer = null;
          }
        } else state.manage.layer = null;
      } else if (!catalog.ok) {
        state.manage.error = (catalog.data && catalog.data.error) || "catalog_unavailable";
      }
      state.manage.revisions =
        revisions.ok && Array.isArray(revisions.data.revisions) ? revisions.data.revisions : [];
      state.manage.credentials =
        credentials.ok && Array.isArray(credentials.data.credentials)
          ? credentials.data.credentials
          : [];
    } catch {
      /* The monitor list still stands when the catalog read fails. */
    }
  }

  async function operatorWrite(path, body) {
    const send = () =>
      api(path, {
        method: "POST",
        body: Object.assign({ expectedRevision: state.manage.revision }, body || {}),
      });
    let result = await send();
    if (result.status === 409) {
      await loadManage();
      result = await send();
      if (!result.ok) {
        state.manage.note =
          "The catalog changed. The current revision was loaded. " +
          ((result.data && result.data.error) || "Try the change again.");
      }
    }
    if (result.ok && result.data && typeof result.data.revision === "number") {
      state.manage.revision = result.data.revision;
    }
    return result;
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
      else if (!result.ok) state.manage.note = rosterNote(action, data);
      else {
        const target = data.targetGroup || data.groupIdHex || "";
        if (data.phase) state.manage.rosterPhase = data.phase;
        if (target) state.manage.rosterTarget = target;
        if (Array.isArray(data.targetRoster) && data.targetRoster.length > 0) {
          state.manage.draft.roster = data.targetRoster.join("\n");
        }
        state.manage.note = rosterNote(action, data);
      }
    } catch {
      state.manage.note = "The server could not be reached. The conversation was not changed.";
    }
    state.acting = false;
    render();
  }

  async function manageChange(path, body, done) {
    if (state.acting) return;
    state.acting = true;
    state.manage.note = "";
    render();
    try {
      const result = await operatorWrite(path, body);
      if (result.status === 401) state.manage.note = "That action needs the operator token.";
      else if (result.ok) {
        state.manage.note = done;
        state.manage.noteKind = "ok";
      } else if (!state.manage.note) {
        state.manage.note = (result.data && result.data.error) || "The change was rejected.";
        state.manage.noteKind = "bad";
      }
    } catch {
      state.manage.note = "The server could not be reached.";
    }
    try {
      await refresh(false);
      if (path === "/v1/operator/settings") await loadInstallation();
    } finally {
      state.acting = false;
      render();
    }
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

  function manageProjectField(key, label) {
    const ids = projectIds();
    const current = state.manage.draft[key] || "";
    if (current && ids.indexOf(current) === -1) ids.push(current);
    if (ids.length === 0) return manageField(key, label);
    return el(
      "label",
      { class: "field" },
      label,
      el(
        "select",
        {
          "data-key": "manage:" + key,
          value: current,
          onchange: (event) => {
            state.manage.draft[key] = event.target.value;
          },
        },
        [""].concat(ids).map((id) => el("option", { value: id, text: id || "Choose a project" })),
      ),
    );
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

  function manageField(key, label) {
    const problem = (state.manage.fieldErrors && state.manage.fieldErrors[key]) || "";
    const id = "manage-" + key;
    return el(
      "label",
      { class: "field", for: id },
      label,
      el("input", {
        id: id,
        "data-key": "manage:" + key,
        type: "text",
        autocomplete: "off",
        value: state.manage.draft[key] || "",
        "aria-invalid": problem ? "true" : "false",
        "aria-describedby": problem ? id + "-error" : "",
        oninput: (event) => {
          state.manage.draft[key] = event.target.value;
          const previous = (state.manage.fieldErrors && state.manage.fieldErrors[key]) || "";
          const next = manageProblem(key, event.target.value);
          if (!state.manage.fieldErrors) state.manage.fieldErrors = {};
          if (next) state.manage.fieldErrors[key] = next;
          else delete state.manage.fieldErrors[key];
          if (next !== previous) render();
        },
      }),
      problem
        ? el("span", { id: id + "-error", class: "small", role: "alert", text: problem })
        : null,
    );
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

  async function loadInstallation() {
    if (!state.token || state.installationLoading) return;
    state.installationLoading = true;
    try {
      const result = await api("/v1/operator/settings");
      if (result.ok) state.installation = result.data;
    } catch {
      /* The settings card says it could not be read. */
    }
    state.installationLoading = false;
    render();
  }

  function switchButton(name, label, current) {
    const next = !current.effective;
    return el("button", {
      type: "button",
      class: current.effective ? "" : "danger",
      text: current.effective ? "Turn " + label + " off" : "Turn " + label + " on",
      disabled: state.acting || (!current.environment && next),
      onclick: () => {
        const body = {};
        body[name] = next;
        askConfirm(
          (next ? "Turn on " : "Turn off ") + label,
          next
            ? "The page allows " + label + ". The server setting can still force them off."
            : "The page turns " +
                label +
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
    });
  }

  function installationCard() {
    const view = state.installation;
    if (!view) {
      return el(
        "section",
        { class: "card" },
        el("header", {}, el("h2", { text: "Installation" })),
        el("p", { class: "empty", text: "Reading installation settings\u2026" }),
      );
    }
    const rows = Array.isArray(view.settings) ? view.settings : [];
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: "Installation" })),
      el(
        "div",
        { class: "body" },
        el("p", {
          class: "small",
          text:
            "Runtime " +
            (view.runtime || "unknown") +
            ". Version " +
            (view.version || "unspecified") +
            ". Failed alerts are kept " +
            ((view.retention && view.retention.failedAlertDays) || 30) +
            " days. Closed incidents are kept " +
            ((view.retention && view.retention.closedIncidentDays) || 90) +
            " days.",
        }),
        el("p", {
          class: "small",
          text:
            "Checks are " +
            (view.checks.effective ? "on" : "off") +
            ". The server " +
            (view.checks.environment ? "allows" : "forces off") +
            " checks through WATCHDOG_ENABLED.",
        }),
        switchButton("checks", "checks", view.checks),
        el("p", {
          class: "small",
          text:
            "Alerts are " +
            (view.alerts.effective ? "on" : "off") +
            ". The server " +
            (view.alerts.environment ? "allows" : "forces off") +
            " alerts through ALERTS_ENABLED.",
        }),
        switchButton("alerts", "alerts", view.alerts),
        el("h3", { text: "Read-only settings" }),
        rows.length === 0
          ? el("p", { class: "empty", text: "No setting list was returned." })
          : table(
              [
                ["Setting", "mono"],
                ["Value", ""],
                ["Source", ""],
              ],
              rows.map((row) =>
                tableRow(
                  [
                    ["Setting", "mono"],
                    ["Value", ""],
                    ["Source", ""],
                  ],
                  [row.name, row.value, row.source],
                ),
              ),
            ),
      ),
    );
  }

  function rowActions(buttons) {
    return [
      el("span", { class: "row-actions" }, buttons),
      el("details", { class: "row-menu" }, el("summary", { text: "Actions" }), buttons),
    ];
  }

  function monitorPaused(id) {
    const layer = state.manage.layer || {};
    const paused = Array.isArray(layer.paused) ? layer.paused : [];
    if (paused.indexOf(id) !== -1) return true;
    const overview = (state.overview && state.overview.monitors) || [];
    const live = overview.find((monitor) => monitor.id === id);
    return live ? live.enabled === false : false;
  }

  function fillMonitor(monitor) {
    const draft = state.manage.draft;
    draft.monitorId = monitor.id || "";
    draft.monitorProject = monitor.project || "";
    draft.monitorName = monitor.name || "";
    draft.monitorKind = monitor.kind || "http";
    draft.monitorUrl = monitor.url || "";
    draft.monitorAddress = monitor.address || "";
    draft.monitorPredicate = monitor.predicate || "";
    draft.monitorEquals = monitor.predicateEquals || "";
    draft.monitorBody = monitor.bodyContains || "";
    draft.monitorStatus = String(monitor.expectedStatus || 200);
    draft.monitorLatency = String(monitor.maxLatencyMs || 0);
    draft.monitorRecord = monitor.recordType || "A";
    draft.monitorExpected = monitor.expected || "";
    draft.monitorWarn = String(monitor.warnDays || 14);
    draft.monitorSha = monitor.sha256 || "";
    draft.monitorProfile = monitor.routingProfile || "";
    draft.monitorHub = monitor.hubName || "";
    draft.monitorRegion = monitor.hubRegion || "";
    draft.monitorInterval = String(monitor.intervalSeconds || 60);
    draft.monitorFailure = String(monitor.failureThreshold || 2);
    draft.monitorRecovery = String(monitor.recoveryThreshold || 2);
    draft.monitorSeverity = monitor.severity || "critical";
    draft.monitorPublic = monitor.public ? "yes" : "";
    draft.monitorSecret = "";
    state.settingsFormOpen = true;
    render();
  }

  function settingsTypeFields() {
    const draft = state.manage.draft;
    const kind = draft.monitorKind || "http";
    const fields = [];
    if (
      kind === "http" ||
      kind === "http_json" ||
      kind === "nostr_relay" ||
      kind === "blossom" ||
      kind === "lightning" ||
      kind === "esplora" ||
      kind === "alby_hub" ||
      kind === "btcpay"
    ) {
      fields.push(manageField("monitorUrl", "HTTPS URL"));
    }
    if (kind === "tcp" || kind === "dns" || kind === "tls_expiry" || kind === "electrum") {
      fields.push(manageField("monitorAddress", kind === "dns" ? "DNS name" : "Host and port"));
    }
    if (kind === "http_json") {
      fields.push(manageField("monitorPredicate", "JSON field, starting with /"));
      fields.push(manageField("monitorEquals", "Expected value"));
    }
    if (kind === "http") {
      fields.push(manageField("monitorBody", "Text the body must contain"));
      fields.push(manageField("monitorStatus", "Expected status"));
      fields.push(manageField("monitorLatency", "Latency limit in milliseconds"));
    }
    if (kind === "dns") {
      fields.push(manageField("monitorRecord", "Record type"));
      fields.push(manageField("monitorExpected", "Expected answer"));
    }
    if (kind === "tls_expiry")
      fields.push(manageField("monitorWarn", "Warn this many days before expiry"));
    if (kind === "blossom") fields.push(manageField("monitorSha", "Expected SHA-256 digest"));
    if (kind === "lightning" || kind === "alby_hub" || kind === "btcpay" || kind === "http") {
      fields.push(
        manageField(
          "monitorSecret",
          kind === "lightning" ? "Read-only macaroon" : "API key or token",
        ),
      );
    }
    if (kind === "alby_hub") {
      fields.push(manageField("monitorProfile", "Routing profile"));
      fields.push(manageField("monitorHub", "Hub name"));
      fields.push(manageField("monitorRegion", "Hub region"));
    }
    fields.push(manageField("monitorInterval", "Check interval in seconds"));
    fields.push(manageField("monitorFailure", "Failures before an alert"));
    fields.push(manageField("monitorRecovery", "Successes before recovery"));
    return fields;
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

  function servicesCard() {
    const layer = state.manage.layer || { projects: [], monitors: [] };
    const projects = Array.isArray(layer.projects) ? layer.projects : [];
    const monitors = Array.isArray(layer.monitors) ? layer.monitors : [];
    const overview = (state.overview && state.overview.monitors) || [];
    const draft = state.manage.draft;
    const builtIn = overview.filter((monitor) => !monitors.some((row) => row.id === monitor.id));
    const types = state.installation ? checkTypes(state.installation.runtime === "cloudflare") : [];
    let kind = draft.monitorKind || "http";
    if (!types.some((item) => item[0] === kind)) {
      kind = "http";
      draft.monitorKind = "http";
    }
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: "Services" })),
      manageNote(),
      el(
        "div",
        { class: "body" },
        el(
          "div",
          { class: "row" },
          el("a", { href: "/setup", text: "Add a service" }),
          el("button", {
            type: "button",
            "data-key": "settings-form",
            text:
              state.settingsFormOpen || draft.monitorId
                ? "Hide monitor form"
                : "Edit or add a monitor",
            onclick: () => {
              state.settingsFormOpen = !(state.settingsFormOpen || draft.monitorId);
              if (!state.settingsFormOpen) {
                draft.monitorId = "";
              }
              render();
            },
          }),
        ),
        projects.map((project) =>
          el(
            "div",
            {},
            el(
              "div",
              { class: "row" },
              el("h3", { class: "grow", text: project.name }),
              rowActions([
                el("button", {
                  type: "button",
                  text: "Rename",
                  disabled: state.acting,
                  onclick: () =>
                    manageChange(
                      "/v1/operator/projects/rename",
                      {
                        id: project.id,
                        name: (draft["rename:" + project.id] || "").trim() || project.name,
                      },
                      "Project renamed.",
                    ),
                }),
                el("button", {
                  type: "button",
                  class: "danger",
                  text: "Remove project",
                  disabled: state.acting,
                  onclick: () =>
                    askConfirm(
                      "Remove " + project.name,
                      "This removes the project only when it has no monitors.",
                      "Remove project",
                      () =>
                        manageChange(
                          "/v1/operator/projects/remove",
                          { id: project.id },
                          "Project removed.",
                        ),
                    ),
                }),
              ]),
            ),
            manageField("rename:" + project.id, "New name for " + project.name),
            monitors
              .filter((monitor) => monitor.project === project.id)
              .map((monitor) => {
                const live = overview.find((row) => row.id === monitor.id);
                const paused = monitorPaused(monitor.id);
                return el(
                  "div",
                  { class: "row" },
                  el("span", {
                    class: "grow",
                    text:
                      monitor.name +
                      " · " +
                      (paused ? "paused" : (live && live.status) || "on") +
                      " · " +
                      kindLabel(monitor.kind) +
                      " · " +
                      (monitor.url || monitor.address || "") +
                      " · every " +
                      (monitor.intervalSeconds || 60) +
                      " s",
                  }),
                  rowActions([
                    el("button", {
                      type: "button",
                      text: "Edit",
                      disabled: state.acting,
                      onclick: () => fillMonitor(monitor),
                    }),
                    el("button", {
                      type: "button",
                      text: paused ? "Resume" : "Pause",
                      disabled: state.acting,
                      onclick: () =>
                        manageChange(
                          paused ? "/v1/operator/monitors/resume" : "/v1/operator/monitors/pause",
                          { id: monitor.id },
                          paused ? "Monitor resumed." : "Monitor paused.",
                        ),
                    }),
                    el("button", {
                      type: "button",
                      class: "danger",
                      text: "Remove",
                      disabled: state.acting,
                      onclick: () =>
                        askConfirm(
                          "Remove " + monitor.name,
                          "Stored checks stay as history.",
                          "Remove",
                          () =>
                            manageChange(
                              "/v1/operator/monitors/remove",
                              { id: monitor.id },
                              "Monitor removed.",
                            ),
                        ),
                    }),
                  ]),
                );
              }),
          ),
        ),
        builtIn.length ? el("h3", { text: "Built-in monitors" }) : null,
        builtIn.length
          ? table(
              [
                ["Monitor", ""],
                ["State", ""],
                ["Type", "wide"],
                ["", ""],
              ],
              builtIn.map((monitor) =>
                tableRow(
                  [
                    ["Monitor", ""],
                    ["State", ""],
                    ["Type", "wide"],
                    ["", ""],
                  ],
                  [
                    monitor.name,
                    el("span", {
                      class: "pill " + (monitor.enabled ? "ok" : "plain"),
                      text: monitor.enabled ? "On" : "Paused",
                    }),
                    kindLabel(monitor.kind),
                    el("button", {
                      type: "button",
                      text: monitor.enabled ? "Pause" : "Resume",
                      disabled: state.acting,
                      onclick: () =>
                        manageChange(
                          monitor.enabled
                            ? "/v1/operator/monitors/pause"
                            : "/v1/operator/monitors/resume",
                          { id: monitor.id },
                          monitor.enabled ? "Monitor paused." : "Monitor resumed.",
                        ),
                    }),
                  ],
                ),
              ),
            )
          : null,
        state.settingsFormOpen || draft.monitorId
          ? [
              el("h3", { text: draft.monitorId ? "Edit a monitor" : "Add a monitor" }),
              manageField("monitorId", "Monitor id"),
              manageProjectField("monitorProject", "Project"),
              manageField("monitorName", "Monitor name"),
              types.length
                ? typePicker("manage:monitorKind", kind, types, (next) => {
                    draft.monitorKind = next;
                    render();
                  })
                : el("p", {
                    class: "small muted",
                    text: "Reading which check types this server can run.",
                  }),
              settingsTypeFields(),
              el("button", {
                type: "button",
                text: "Try this check",
                disabled: state.acting,
                onclick: async () => {
                  const result = await api("/v1/operator/monitors/try", {
                    method: "POST",
                    body: monitorDraftBody(),
                  });
                  state.manage.note = result.ok
                    ? "This check was tried once and was not saved. Result: " +
                      ((result.data && result.data.status) || "unknown") +
                      "."
                    : (result.data && result.data.error) || "The check was not tried.";
                  state.manage.noteKind = result.ok ? "ok" : "bad";
                  render();
                },
              }),
              el("button", {
                type: "button",
                text: "Save monitor",
                disabled: state.acting,
                onclick: () => {
                  const body = monitorDraftBody();
                  const errors = {};
                  if (!body.id) errors.monitorId = "Enter a monitor id.";
                  else {
                    const idProblem = manageProblem("monitorId", body.id);
                    if (idProblem) errors.monitorId = idProblem;
                  }
                  if (!body.name) errors.monitorName = "Enter a monitor name.";
                  if (!body.project) errors.monitorProject = "Choose a project.";
                  const urlProblem = manageProblem("monitorUrl", body.url);
                  if (urlProblem) errors.monitorUrl = urlProblem;
                  const intervalProblem = manageProblem(
                    "monitorInterval",
                    draft.monitorInterval || "",
                  );
                  if (intervalProblem) errors.monitorInterval = intervalProblem;
                  const failureProblem = manageProblem(
                    "monitorFailure",
                    draft.monitorFailure || "",
                  );
                  if (failureProblem) errors.monitorFailure = failureProblem;
                  const recoveryProblem = manageProblem(
                    "monitorRecovery",
                    draft.monitorRecovery || "",
                  );
                  if (recoveryProblem) errors.monitorRecovery = recoveryProblem;
                  if (Object.keys(errors).length) {
                    state.manage.fieldErrors = errors;
                    state.manage.note = "Fix the marked fields. Nothing was saved.";
                    state.manage.noteKind = "bad";
                    render();
                    return;
                  }
                  state.manage.fieldErrors = {};
                  const existing = monitors.some((monitor) => monitor.id === body.id);
                  return manageChange(
                    existing ? "/v1/operator/monitors/edit" : "/v1/operator/monitors",
                    body,
                    "Monitor saved.",
                  );
                },
              }),
            ]
          : null,
      ),
    );
  }

  function channelLine(label, ready, missing, transport, projectId) {
    return el(
      "div",
      { class: "row" },
      el(
        "div",
        { class: "grow" },
        el("span", { text: label }),
        el("span", {
          class: "pill " + (ready ? "ok" : "warn"),
          text: ready ? "Ready" : "Not ready",
        }),
        ready
          ? null
          : el(
              "p",
              { class: "small muted channel-missing" },
              missing,
              transport === "nip17" || transport === "marmot"
                ? [" ", el("a", { href: "/setup", text: "Set up a project" })]
                : null,
            ),
      ),
      el("button", {
        type: "button",
        text: "Send test",
        disabled: state.acting || !ready,
        onclick: () => {
          state.test.projectId = projectId;
          state.test.transport = transport;
          sendTest();
        },
      }),
    );
  }

  function alertsCard() {
    const layer = state.manage.layer || { projects: [], routes: {} };
    const projects = alertProjects();
    const routes = layer.routes || {};
    const draft = state.manage.draft;
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: "Alerts" })),
      manageNote(),
      state.test.result ? notice(state.test.result[0], state.test.result[1]) : null,
      el(
        "div",
        { class: "body" },
        projects.length === 0
          ? el("p", { class: "empty", text: "No operator project is saved." })
          : projects.map((project) => {
              const route = routes[project.id] || {};
              const ready = state.alertReady[project.id] || {};
              const nostrReady = ready.join === "joined" && ready.recipientTokenReady === true;
              const nostrMissing =
                ready.join !== "joined"
                  ? "The recipient has not joined the conversation."
                  : "The recipient has no push token yet.";
              return el(
                "div",
                {},
                el("h3", { text: project.name }),
                channelLine(
                  route.conversation === "group" ? "Nostr group" : "Nostr direct",
                  nostrReady,
                  nostrMissing,
                  route.conversation === "group" ? "marmot" : "nip17",
                  project.id,
                ),
                channelLine(
                  "Telegram",
                  Boolean(route.telegramCredential && route.telegramChat),
                  !route.telegramCredential
                    ? "Add a Telegram credential id in the route below."
                    : "Add a Telegram chat id in the route below.",
                  "telegram",
                  project.id,
                ),
                channelLine(
                  "Webhook",
                  Boolean(route.webhookUrl),
                  "Add a webhook URL in the route below.",
                  "webhook",
                  project.id,
                ),
                channelLine(
                  "Email",
                  Boolean(route.emailCredential && (route.emailRecipients || []).length),
                  !route.emailCredential
                    ? "Add an email credential id in the route below."
                    : "Add at least one email recipient in the route below.",
                  "email",
                  project.id,
                ),
              );
            }),
        el(
          "details",
          {
            class: "settings-block",
            open: state.manage.editingRoute ? true : false,
            ontoggle: (event) => {
              state.manage.editingRoute = event.target.open;
            },
          },
          el("summary", { text: "Edit notification route" }),
          manageProjectField("routeProject", "Project"),
          el("h3", { text: "Nostr" }),
          manageField("recipient", "Recipient public key"),
          el(
            "label",
            { class: "small" },
            el("input", {
              "data-key": "manage:group",
              type: "checkbox",
              checked: draft.group ? true : false,
              onchange: (event) => {
                draft.group = event.target.checked;
              },
            }),
            " Use a group conversation",
          ),
          draft.group ? manageField("groupName", "Group name") : null,
          el("h3", { text: "Webhook" }),
          manageField("webhookUrl", "Webhook URL"),
          el("h3", { text: "Telegram" }),
          manageField("telegramCredential", "Telegram credential id"),
          manageField("telegramChat", "Telegram chat id"),
          el("h3", { text: "Email" }),
          manageField("emailCredential", "Email credential id"),
          manageField("emailRecipients", "Email recipients, comma separated"),
          el("button", {
            type: "button",
            text: "Save route",
            disabled: state.acting,
            onclick: () =>
              manageChange(
                "/v1/operator/routes",
                {
                  project: (draft.routeProject || "").trim(),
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
              ),
          }),
        ),
        el(
          "details",
          { class: "settings-block" },
          el("summary", { text: "Change group roster" }),
          el(
            "ol",
            { class: "setup-steps" },
            ["prepare", "qualified", "committed"].map((phase, index) =>
              el(
                "li",
                {},
                el("span", {
                  class: "pill " + (state.manage.rosterPhase === phase ? "info" : "plain"),
                  text:
                    index +
                    1 +
                    ". " +
                    (phase === "qualified"
                      ? "Qualification"
                      : phase.charAt(0).toUpperCase() + phase.slice(1)),
                }),
              ),
            ),
          ),
          el("p", {
            class: "small",
            text: "Prepare opens a new conversation for the whole roster. The current conversation stays active until you commit. A direct conversation is refused. A removed account keeps messages it already decrypted. Saving the notification route does not change the conversation.",
          }),
          el(
            "label",
            { class: "small" },
            "Roster, one public key per line",
            el("textarea", {
              "data-key": "manage:roster",
              rows: "4",
              autocomplete: "off",
              value: state.manage.draft.roster || "",
              oninput: (event) => {
                state.manage.draft.roster = event.target.value;
              },
            }),
          ),
          manageField("rosterOperation", "Transition id"),
          el(
            "div",
            { class: "row" },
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
              text: "Cancel",
              disabled: state.acting,
              onclick: () => changeRoster("cancel"),
            }),
          ),
        ),
      ),
    );
  }

  function historyCard() {
    const layer = state.manage.layer || { removedMonitors: [] };
    const removed = Array.isArray(layer.removedMonitors) ? layer.removedMonitors : [];
    const draft = state.manage.draft;
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: "History" })),
      manageNote(),
      el(
        "div",
        { class: "body" },
        el("h3", { text: "Revisions" }),
        state.manage.revisions.length === 0
          ? el("p", { class: "empty", text: "No catalog revision is stored." })
          : state.manage.revisions.map((row) =>
              el(
                "div",
                { class: "row" },
                el("span", {
                  class: "grow",
                  text: "Revision " + row.id + " by " + (row.author || "") + " at " + clock(row.at),
                }),
                row.id === state.manage.revision
                  ? el("span", { class: "small muted", text: "current" })
                  : el("button", {
                      type: "button",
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
              ),
            ),
        el("h3", { text: "Archived monitor history" }),
        el("p", {
          class: "small muted",
          text: "A removed monitor keeps the checks already stored for its id.",
        }),
        removed.map((id) =>
          el(
            "div",
            { class: "row" },
            el("span", { class: "mono grow", text: id }),
            el("button", {
              type: "button",
              text: "Show history",
              disabled: state.acting,
              onclick: () => showHistory(id),
            }),
          ),
        ),
        el(
          "div",
          { class: "row" },
          manageField("archiveId", "Monitor id"),
          el("button", {
            type: "button",
            text: "Show history",
            disabled: state.acting,
            onclick: () => showHistory(draft.archiveId),
          }),
        ),
        state.manage.archiveText ? el("p", { text: state.manage.archiveText }) : null,
      ),
    );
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
          "aria-current": section === id ? "page" : false,
        }),
      ),
    );
  }

  function credentialsCard() {
    const rows = state.manage.credentials || [];
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: "Credentials" })),
      manageNote(),
      el(
        "div",
        { class: "body" },
        rows.length === 0
          ? el("p", { class: "empty", text: "No credential is stored." })
          : rows.map((row) =>
              el(
                "div",
                { class: "row" },
                el("span", {
                  class: "grow",
                  text:
                    (row.projectId || "") +
                    " · " +
                    (row.purpose || "") +
                    " · " +
                    (row.usable ? "usable" : "not usable"),
                }),
                rowActions([
                  el("button", {
                    type: "button",
                    text: "Rotate",
                    onclick: () =>
                      askConfirm(
                        "Rotate this credential",
                        "The previous secret stops working.",
                        "Rotate",
                        () =>
                          manageChange(
                            "/v1/operator/credentials/rotate",
                            { id: row.id },
                            "Credential rotated.",
                          ),
                      ),
                  }),
                  el("button", {
                    type: "button",
                    text: "Revoke",
                    onclick: () =>
                      askConfirm(
                        "Revoke this credential",
                        "It can no longer be used.",
                        "Revoke",
                        () =>
                          manageChange(
                            "/v1/operator/credentials/revoke",
                            { id: row.id },
                            "Credential revoked.",
                          ),
                      ),
                  }),
                  el("button", {
                    type: "button",
                    class: "danger",
                    text: "Delete",
                    onclick: () =>
                      askConfirm(
                        "Delete this credential",
                        "The sealed secret is removed.",
                        "Delete",
                        () =>
                          manageChange(
                            "/v1/operator/credentials/delete",
                            { id: row.id },
                            "Credential deleted.",
                          ),
                      ),
                  }),
                ]),
              ),
            ),
        el("button", {
          type: "button",
          text: "Download credential backup",
          onclick: () =>
            manageChange(
              "/v1/operator/credentials/backup",
              {},
              "Backup prepared. It does not include plaintext.",
            ),
        }),
      ),
    );
  }

  function settingsPanel() {
    const section = state.settingsSection || "services";
    const panels = [settingsNav()];
    if (section === "installation") panels.push(installationCard());
    else if (section === "credentials") panels.push(credentialsCard());
    else if (section === "services") panels.push(servicesCard());
    else if (section === "history") panels.push(historyCard());
    else panels.push(alertsCard());
    return panels;
  }

  function tabPanels(overview) {
    const enabled = overview.monitors.filter((monitor) => monitor.enabled);
    const tab = state.tab;
    if (tab === "overview") {
      return [
        overview.monitors.length === 0
          ? el(
              "section",
              { class: "card" },
              el(
                "div",
                { class: "body" },
                el("h2", { text: "Add your first service" }),
                el("p", { text: "No monitor is configured yet." }),
                el("a", { href: "/setup", text: "Set up a project" }),
              ),
            )
          : null,
        operatorBanner(overview, enabled),
        overviewMetrics(overview, enabled),
        el(
          "div",
          { class: "command" },
          exceptionsSection(overview, enabled),
          postureSection(overview, enabled),
        ),
        estateSection(overview),
        recentContext(),
      ];
    }
    if (tab === "monitors") return [monitorsCard(overview)];
    if (tab === "incidents" && state.operator) {
      const now = overview.generatedAt;
      return [
        incidentsTabIntro(now),
        openIncidentsCard(now),
        timelineCard(now),
        closedIncidentsCard(),
      ].filter(Boolean);
    }
    if (tab === "security") return [securityMonitorsCard(overview)];
    if (tab === "notifications" && state.operator) {
      return [deliveryCard(), testCard(overview)];
    }
    if (tab === "system") return [systemPanel(overview)];
    if (tab === "settings" && state.operator) {
      return settingsPanel();
    }
    return [
      operatorBanner(overview, enabled),
      el(
        "div",
        { class: "command" },
        exceptionsSection(overview, enabled),
        postureSection(overview, enabled),
      ),
      coverageSection(overview, enabled),
    ];
  }

  function installationPills(overview) {
    const scheduler = overview.scheduler || {};
    const stale =
      overview.monitoringEnabled &&
      (scheduler.state === "stale" ||
        state.evidence.overview.stale ||
        state.evidence.overview.failed);
    const checks = !overview.monitoringEnabled
      ? "Checks off"
      : stale
        ? "Checks stale"
        : "Checks on";
    const alerts = overview.alertsEnabled ? "Alerts on" : "Alerts off";
    return el(
      "div",
      { class: "row installation-pills" },
      el("span", {
        class: "pill plain " + (!overview.monitoringEnabled || stale ? "warn" : "ok"),
        text: checks,
      }),
      el("span", {
        class: "pill plain " + (overview.alertsEnabled ? "ok" : "warn"),
        text: alerts,
      }),
    );
  }

  function loadingDashboard() {
    return el(
      "main",
      { class: "dashboard-main page", id: "dashboard-main", "aria-busy": "true" },
      brand("compact"),
      el("div", { class: "skeleton skeleton-nav" }),
      el("div", { class: "skeleton skeleton-banner" }),
      el("div", { class: "skeleton skeleton-card" }),
      el("p", { class: "muted small", role: "status", text: "Loading dashboard\u2026" }),
    );
  }

  function sectionTitle() {
    const tab = DASHBOARD_TABS.find(([id]) => id === state.tab);
    return tab ? tab[1] : "Overview";
  }

  function dashboardView() {
    const overview = state.overview;
    const children = [];
    if (state.loadError) {
      children.push(el("p", { class: "notice warn", role: "alert", text: state.loadError }));
    }
    if (state.message) {
      if (state.message.length > 2) {
        children.push(
          el(
            "p",
            { class: "notice bad pinned", role: "alert" },
            state.message[1],
            explainNode(state.message[2]),
            ".",
          ),
        );
      } else {
        children.push(notice(state.message[0] + " pinned", state.message[1]));
      }
    }
    if (state.undoIds.length) {
      children.push(
        el(
          "p",
          { class: "notice ok", role: "status" },
          "Dismissed. ",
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
      children.push(
        notice(
          "warn",
          "Signed in with the read token. Incidents, failed alerts and actions need the operator token.",
        ),
      );
    }
    children.push(...tabPanels(overview));
    children.push(
      el("p", {
        id: "live",
        class: "live",
        role: "status",
        text: (state.message && state.message[1]) || state.loadError || "",
      }),
    );
    children.push(confirmDialog());
    return el(
      "div",
      { class: "shell" + (state.collapsed ? " collapsed" : "") },
      el("a", { class: "skip", href: "#dashboard-main", text: "Skip to content" }),
      el(
        "aside",
        { class: "sidebar" },
        el(
          "a",
          {
            class: "sidebar-brand",
            href: "#overview",
            "aria-label": "Watchdog by NostrMash",
            onclick: (event) => {
              event.preventDefault();
              navigate("overview");
            },
          },
          brand("compact"),
          brand("mark"),
        ),
        navBar(),
        el(
          "div",
          { class: "sidebar-foot" },
          el("button", {
            type: "button",
            "data-key": "collapse",
            "aria-pressed": state.collapsed ? "true" : "false",
            "aria-label": state.collapsed ? "Expand sidebar" : "Collapse sidebar",
            text: state.collapsed ? "Expand" : "Collapse",
            onclick: () => {
              state.collapsed = !state.collapsed;
              render();
            },
          }),
        ),
      ),
      el(
        "div",
        { class: "workspace" },
        el(
          "div",
          { class: "topbar" },
          el(
            "a",
            {
              class: "topbar-brand",
              href: "#overview",
              "aria-label": "Watchdog by NostrMash",
              onclick: (event) => {
                event.preventDefault();
                navigate("overview");
              },
            },
            brand("compact"),
          ),
          el(
            "div",
            { class: "grow" },
            el("h1", { id: "section-heading", tabindex: "-1", text: sectionTitle() }),
            el(
              "div",
              { class: "context-line" },
              el("span", { text: state.operator ? "Operator" : "Read-only" }),
              el("span", {
                class: "telemetry",
                text:
                  "Updated " +
                  ago(overview.generatedAt, Date.now()) +
                  (state.evidence.overview.stale || state.loadError
                    ? " · stale last successful data"
                    : ""),
              }),
              installationPills(overview),
            ),
          ),
          el(
            "div",
            { class: "topbar-actions" },
            state.busy ? el("span", { class: "small muted", text: "Refreshing\u2026" }) : null,
            themeButton(),
            el("button", {
              type: "button",
              "data-key": "refresh",
              text: "Refresh",
              disabled: state.busy,
              title: "Refresh (R)",
              onclick: () => refresh(true),
            }),
            el("button", { type: "button", text: "Sign out", onclick: () => signOut("") }),
          ),
        ),
        el(
          "main",
          {
            class: "dashboard-main page",
            id: "dashboard-main",
          },
          children,
        ),
        mobileNav(),
      ),
    );
  }

  function confirmDialog() {
    const pending = state.confirm;
    if (!pending) return null;
    return el(
      "dialog",
      {
        id: "confirm-dialog",
        class: "confirm",
        oncancel: (event) => {
          event.preventDefault();
          state.confirm = null;
          state.focusReturn = state.confirmReturn;
          render();
        },
      },
      el("h2", { text: pending.title }),
      el("p", { text: pending.body }),
      el(
        "div",
        { class: "row" },
        el("button", {
          type: "button",
          "data-key": "confirm-cancel",
          text: "Cancel",
          onclick: () => {
            state.confirm = null;
            state.focusReturn = state.confirmReturn;
            render();
          },
        }),
        el("button", {
          type: "button",
          class: "danger",
          "data-key": "confirm-accept",
          text: pending.label,
          onclick: () => {
            const action = pending.action;
            state.confirm = null;
            state.focusReturn = state.confirmReturn;
            render();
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
      if (heading) {
        heading.setAttribute("tabindex", "-1");
        heading.focus();
      }
      return;
    }
    if (!key) return;
    for (const node of app.querySelectorAll("[data-key]")) {
      if (node.dataset.key !== key) continue;
      if (document.activeElement !== node) node.focus();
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
    document.addEventListener("visibilitychange", () => {
      if (!document.hidden && state.token) refresh(false);
    });
    document.addEventListener("keydown", (event) => {
      if (!state.token || view === "public" || state.busy) return;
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
      const choosing =
        app.contains(document.activeElement) && document.activeElement.tagName === "SELECT";
      const typing =
        document.activeElement &&
        (document.activeElement.tagName === "TEXTAREA" ||
          document.activeElement.getAttribute("type") === "search") &&
        app.contains(document.activeElement);
      if (!document.hidden && !choosing && !typing && !state.confirm) refresh(false);
    }, 60000);
  }

  if (view === "operator") startOperator();
})();
