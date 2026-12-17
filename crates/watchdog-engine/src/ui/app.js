(() => {
  "use strict";

  const DAY = 86400000;
  const TOKEN_KEY = "watchdog.token";
  const view = document.body.dataset.view;
  const app = document.getElementById("app");

  /* A description of a node. The page patches these onto the existing DOM,
     so a field the operator is typing in is reused instead of rebuilt.
     Every server value becomes a text node or an attribute. Nothing is
     parsed as HTML. */
  function el(tag, props, ...children) {
    const source = props || {};
    const next = {};
    const kids = [];
    for (const name of Object.keys(source)) {
      if (name === "text") {
        if (source.text !== undefined && source.text !== null && source.text !== false) {
          kids.push(String(source.text));
        }
      } else next[name] = source[name];
    }
    for (const child of children.flat()) {
      if (child === null || child === undefined || child === false) continue;
      kids.push(child);
    }
    return {
      tag: tag,
      props: next,
      children: kids,
      key: next.key || next["data-key"] || "",
      ns: "",
    };
  }

  function mount(vnode) {
    if (typeof vnode === "string" || typeof vnode === "number") {
      return document.createTextNode(String(vnode));
    }
    const node = vnode.ns
      ? document.createElementNS(vnode.ns, vnode.tag)
      : document.createElement(vnode.tag);
    node.__props = {};
    node.__vnode = vnode;
    applyProps(node, vnode.props, {});
    for (const child of vnode.children) node.appendChild(mount(child));
    applyValue(node, vnode.props);
    return node;
  }

  function applyValue(node, props) {
    if (!props || props.value === undefined || props.value === null || props.value === false)
      return;
    const tag = node.tagName;
    if (tag !== "INPUT" && tag !== "TEXTAREA" && tag !== "SELECT" && tag !== "OPTION") return;
    const text = String(props.value);
    if (node.value === text) return;
    const start = document.activeElement === node ? node.selectionStart : null;
    const end = document.activeElement === node ? node.selectionEnd : null;
    node.value = text;
    if (start !== null && node.setSelectionRange) {
      try {
        node.setSelectionRange(start, end);
      } catch {
        /* Number inputs have no selection. */
      }
    }
  }

  function applyProps(node, props, old) {
    for (const name of Object.keys(old)) {
      if (name in props) continue;
      if (name.startsWith("on") && typeof old[name] === "function") {
        node.removeEventListener(name.slice(2), old[name]);
      } else if (name === "disabled") node.disabled = false;
      else if (name === "checked") node.checked = false;
      else if (name !== "key" && name !== "value") node.removeAttribute(name);
    }
    for (const name of Object.keys(old)) {
      if (name.startsWith("on") && typeof old[name] === "function" && props[name] !== old[name]) {
        node.removeEventListener(name.slice(2), old[name]);
      }
    }
    for (const name of Object.keys(props)) {
      const value = props[name];
      if (name === "key" || name === "value") continue;
      if (name.startsWith("on")) {
        if (typeof value === "function" && value !== old[name]) {
          node.addEventListener(name.slice(2), value);
        }
        continue;
      }
      if (name === "checked" || name === "selected") {
        node[name] = Boolean(value);
        continue;
      }
      if (name === "disabled") {
        node.disabled = value !== false && value !== null && value !== undefined;
        continue;
      }
      if (value === null || value === undefined || value === false) {
        node.removeAttribute(name);
        continue;
      }
      node.setAttribute(name, value === true ? "" : String(value));
    }
    node.__props = props;
  }

  function update(node, vnode) {
    node.__vnode = vnode;
    applyProps(node, vnode.props, node.__props || {});
    patchChildren(node, vnode.children);
    applyValue(node, vnode.props);
  }

  function sameNode(node, vnode) {
    const previous = node.__vnode;
    if (!previous || node.nodeType !== 1) return false;
    if (previous.tag !== vnode.tag || previous.ns !== vnode.ns) return false;
    if (vnode.key || previous.key) return vnode.key === previous.key;
    return true;
  }

  function patchChildren(parent, next) {
    const pool = [];
    for (const child of parent.childNodes) pool.push(child);
    const fresh = [];
    for (const vnode of next) {
      let node = null;
      const textual = typeof vnode === "string" || typeof vnode === "number";
      for (let index = 0; index < pool.length; index += 1) {
        const candidate = pool[index];
        if (!candidate) continue;
        if (textual) {
          if (candidate.nodeType === 3) {
            node = candidate;
            pool[index] = null;
            if (node.nodeValue !== String(vnode)) node.nodeValue = String(vnode);
            break;
          }
          continue;
        }
        if (sameNode(candidate, vnode)) {
          node = candidate;
          pool[index] = null;
          break;
        }
      }
      if (!node) node = mount(vnode);
      else if (!textual) update(node, vnode);
      fresh.push(node);
    }
    for (const node of fresh) parent.appendChild(node);
    for (const node of pool) {
      if (node) node.remove();
    }
  }

  function replace(parent, ...children) {
    const next = [];
    for (const child of children.flat()) {
      if (child !== null && child !== undefined && child !== false) next.push(child);
    }
    patchChildren(parent, next);
  }

  function percent(ratio) {
    if (typeof ratio !== "number") return "\u2014";
    return (Math.floor(ratio * 10000 + 1e-6) / 100).toFixed(2) + "%";
  }

  function duration(ms) {
    const seconds = Math.max(0, Math.round(ms / 1000));
    if (seconds < 60) return seconds + " s";
    const minutes = Math.floor(seconds / 60);
    if (minutes < 60) return minutes + " min";
    const hours = Math.floor(minutes / 60);
    const spareMinutes = minutes % 60;
    if (hours < 48) return spareMinutes ? hours + " h " + spareMinutes + " min" : hours + " h";
    const days = Math.floor(hours / 24);
    const spareHours = hours % 24;
    return spareHours ? days + " d " + spareHours + " h" : days + " d";
  }

  function countPhrase(count, one, many) {
    return count + " " + (count === 1 ? one : many);
  }

  function ago(at, now) {
    if (typeof at !== "number") return "never";
    const age = now - at;
    return age < 5000 ? "just now" : duration(age) + " ago";
  }

  function clock(at) {
    return typeof at === "number" ? new Date(at).toLocaleString() : "\u2014";
  }

  function utcDate(at) {
    return new Date(at).toISOString().slice(0, 10);
  }

  function latency(ms) {
    return typeof ms === "number" ? ms + " ms" : "\u2014";
  }

  /* The SVG namespace is an identifier. The page does not request it. */
  const SVG = "htt" + "p://www.w3.org/2000/svg";
  const TRANSPORT_WORD = {
    published: "published",
    push_trigger_accepted: "push trigger",
    failed: "failed",
    dead_letter: "dead letter",
    queued: "queued",
    retrying: "retrying",
    relay_accepted: "relay accepted",
  };

  function wordLabel(word) {
    return TRANSPORT_WORD[word] || word;
  }

  function svgEl(tag, props, ...children) {
    const node = el(tag, props, ...children);
    node.ns = SVG;
    return node;
  }

  function latencyChart(checks) {
    const points = checks.filter((check) => typeof check.latencyMs === "number").reverse();
    if (points.length < 2) return null;
    const width = 640;
    const height = 72;
    const pad = 4;
    const peak = Math.max.apply(
      null,
      points.map((check) => check.latencyMs),
    );
    const coords = points
      .map((check, index) => {
        const x = pad + (index / (points.length - 1)) * (width - pad * 2);
        const y = height - pad - (check.latencyMs / Math.max(peak, 1)) * (height - pad * 2);
        return x.toFixed(1) + "," + y.toFixed(1);
      })
      .join(" ");
    return svgEl(
      "svg",
      {
        class: "chart",
        viewBox: "0 0 " + width + " " + height,
        role: "img",
        "aria-label": "Latency of the last " + points.length + " checks, peak " + peak + " ms",
      },
      svgEl("polyline", {
        points: coords,
        fill: "none",
        stroke: "currentColor",
        "stroke-width": "2",
      }),
      svgEl("text", { x: "4", y: "12", class: "axis" }, "peak " + peak + " ms"),
    );
  }

  function uptimeChart(days) {
    if (!Array.isArray(days) || days.length === 0) return null;
    const width = 640;
    const height = 72;
    const bar = width / days.length;
    const recorded = days.filter((day) => typeof day.uptime === "number");
    if (recorded.length === 0) return null;
    return svgEl(
      "svg",
      {
        class: "chart",
        viewBox: "0 0 " + width + " " + height,
        role: "img",
        "aria-label": "Daily uptime from the history route",
      },
      days.map((day, index) => {
        const missing = typeof day.uptime !== "number";
        const ratio = missing ? 0 : day.uptime;
        const barHeight = missing ? 2 : ratio * (height - 8);
        const fill = missing
          ? "var(--none)"
          : ratio >= 1
            ? "var(--ok)"
            : ratio >= 0.98
              ? "var(--warn)"
              : "var(--bad)";
        return svgEl("rect", {
          x: (index * bar + 1).toFixed(1),
          y: (height - 4 - barHeight).toFixed(1),
          width: Math.max(bar - 2, 1).toFixed(1),
          height: Math.max(barHeight, ratio > 0 ? 1 : 0).toFixed(1),
          fill: fill,
        });
      }),
    );
  }

  function dayClass(ratio) {
    if (typeof ratio !== "number") return "";
    if (ratio >= 1) return "ok";
    return ratio >= 0.98 ? "warn" : "bad";
  }

  function bars(firstDay, daily) {
    const days = Array.isArray(daily) ? daily : [];
    const failed = days.filter((ratio) => typeof ratio === "number" && ratio < 1).length;
    const recorded = days.filter((ratio) => typeof ratio === "number").length;
    return el(
      "div",
      {
        class: "bars",
        role: "img",
        "aria-label":
          "Daily uptime for the last " +
          days.length +
          " days. " +
          recorded +
          " days have data and " +
          failed +
          " of them had failed checks.",
      },
      days.map((ratio, index) =>
        el("span", {
          class: "bar " + (dayClass(ratio) || "empty"),
          title:
            utcDate(firstDay + index * DAY) +
            ": " +
            (typeof ratio === "number" ? percent(ratio) : "no data"),
        }),
      ),
    );
  }

  function notice(kind, text) {
    return el("p", { class: "notice " + kind, role: "status", text });
  }

  /* A table whose cells carry the name of their column, so that a narrow
     screen can show each row as a labelled list. `columns` holds
     [label, class] pairs and a cell is text, a node or a list of nodes. */
  function tableRow(columns, cells) {
    return el(
      "tr",
      {},
      cells.map((content, index) => {
        const [label, kind] = columns[index];
        const props = { class: kind, "data-label": label || null };
        return typeof content === "string"
          ? el("td", { ...props, text: content })
          : el("td", props, content);
      }),
    );
  }

  function table(columns, rows) {
    return el(
      "div",
      { class: "scroll" },
      el(
        "table",
        { class: "stack" },
        el(
          "thead",
          {},
          el(
            "tr",
            {},
            columns.map(([label, kind]) => el("th", { class: kind, text: label })),
          ),
        ),
        el("tbody", {}, rows),
      ),
    );
  }

  /* ---------------------------------------------------------------- */
  /* Public status page                                                */
  /* ---------------------------------------------------------------- */

  const PUBLIC_STATUS = {
    operational: ["ok", "Operational"],
    degraded: ["warn", "Degraded"],
    outage: ["bad", "Outage"],
    maintenance: ["info", "Maintenance"],
    unknown: ["", "No data"],
  };

  const PUBLIC_BANNER = {
    operational: "All services are operational",
    degraded: "Some services are degraded",
    outage: "Some services are down",
    maintenance: "Some services are under maintenance",
    unknown: "Current status is not known",
  };

  function publicService(firstDay, monitor) {
    const [kind, label] = PUBLIC_STATUS[monitor.status] || PUBLIC_STATUS.unknown;
    const days = Array.isArray(monitor.dailyUptime) ? monitor.dailyUptime.length : 0;
    return el(
      "div",
      { class: "service" },
      el(
        "div",
        { class: "row" },
        el("strong", { class: "grow", text: monitor.name }),
        el("span", { class: "pill " + kind, text: label }),
      ),
      bars(firstDay, monitor.dailyUptime),
      el(
        "div",
        { class: "legend small muted" },
        el("span", { class: "wide", text: days + " days ago" }),
        el("span", { class: "narrow", text: Math.min(days, 30) + " days ago" }),
        el("span", {
          class: "num",
          text: percent(monitor.uptime && monitor.uptime["90d"]) + " over 90 days",
        }),
        el("span", { text: "Today" }),
      ),
    );
  }

  function renderPublic(data, failure) {
    const title = (data && data.title) || document.title;
    const children = [el("div", { class: "topbar" }, el("h1", { class: "grow", text: title }))];
    if (failure) children.push(notice("warn", failure));
    if (data) {
      const overall = PUBLIC_STATUS[data.status] ? data.status : "unknown";
      children.push(
        el("div", {
          class: "banner " + PUBLIC_STATUS[overall][0],
          role: "status",
          text: PUBLIC_BANNER[overall],
        }),
      );
      const groups = Array.isArray(data.groups) ? data.groups : [];
      if (groups.length === 0) {
        children.push(
          el(
            "section",
            { class: "card" },
            el("p", { class: "empty", text: "No services are published on this page." }),
          ),
        );
      }
      for (const group of groups) {
        children.push(
          el(
            "section",
            { class: "card" },
            el("header", {}, el("h2", { text: group.name })),
            group.monitors.map((monitor) => publicService(data.firstDay, monitor)),
          ),
        );
      }
      children.push(
        el("footer", {
          text:
            "Updated " +
            clock(data.generatedAt) +
            ". Uptime is the share of checks that passed. Each bar is one UTC day.",
        }),
      );
    }
    replace(app, children);
  }

  async function loadPublic(previous) {
    let data = previous;
    let failure = null;
    try {
      const response = await fetch("/v1/public/status", { credentials: "omit" });
      if (response.ok) data = await response.json();
      else if (response.status === 404) {
        data = null;
        failure = "The status page is not enabled on this server.";
      } else failure = "The status could not be loaded. This page retries every minute.";
    } catch {
      failure = "The status could not be loaded. This page retries every minute.";
    }
    renderPublic(data, failure);
    return data;
  }

  async function startPublic() {
    let data = await loadPublic(null);
    setInterval(async () => {
      if (!document.hidden) data = await loadPublic(data);
    }, 60000);
  }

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
    ["Status", "status"],
    ["Monitor", ""],
    ["Last check", "num wide"],
    ["Latency", "num right wide"],
    ["Daily uptime", ""],
    ["30 days", "num right medium"],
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
    operator: true,
    overview: null,
    daily: {},
    firstDay: 0,
    openIncidents: [],
    closedIncidents: [],
    failed: [],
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
      error: "",
      rosterPhase: "",
    },
    tab: "overview",
    monitorFilter: "",
    monitorFilterKind: "all",
    incidentFilter: "all",
    confirm: null,
    maintenanceNote: {},
    system: null,
    deliveryFilter: "all",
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
  ];

  const DASHBOARD_TABS = [
    ["overview", "Overview"],
    ["monitors", "Monitors"],
    ["incidents", "Incidents"],
    ["security", "Security"],
    ["notifications", "Notifications"],
    ["system", "System"],
    ["admin", "Admin"],
  ];

  function currentRoute() {
    const raw = (location.hash || "#overview").replace(/^#/, "");
    const queryAt = raw.indexOf("?");
    const path = queryAt === -1 ? raw : raw.slice(0, queryAt);
    const query = queryAt === -1 ? "" : raw.slice(queryAt + 1);
    const parts = path.split("/").filter(Boolean);
    const tab = parts[0] || "overview";
    const allowed = DASHBOARD_TABS.some(([id]) => id === tab);
    const params = new URLSearchParams(query);
    return {
      tab: allowed ? tab : "overview",
      monitorId: parts[1] || "",
      state: params.get("state") || "",
      q: params.get("q") || "",
    };
  }

  function syncRoute() {
    const route = currentRoute();
    state.tab = route.tab;
    if (route.tab === "monitors") {
      state.monitorFilterKind = route.state || "all";
      state.monitorFilter = route.monitorId ? "" : route.q;
    }
    if (route.tab === "incidents" && route.state) state.incidentFilter = route.state;
    if (route.monitorId) {
      state.monitorFilterKind = "all";
      state.monitorFilter = "";
      state.expanded[route.monitorId] = true;
      if (!state.detail[route.monitorId]) loadDetail(route.monitorId);
    }
    if (route.tab === "system") loadSystem();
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
    render();
    if (monitorId) focusMonitorRow(monitorId);
  }

  function askConfirm(title, body, label, action) {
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
      deliveries: [],
      expanded: {},
      detail: {},
      message: null,
      loadError: "",
      refreshes: 0,
      monitorFilterKind: "all",
      monitorFilter: "",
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
      error: "",
      rosterPhase: "",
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
        signOut("That token was not accepted.");
        return;
      }
      if (overview.status === 503 && overview.data.error === "not_configured") {
        signOut("No operator or read token is configured on this server.");
        return;
      }
      if (!overview.ok) {
        state.loadError = "The server answered " + overview.status + ". Showing the last result.";
        return;
      }
      state.loadError = "";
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
        const [open, closed, failed, deliveries] = await Promise.all([
          api("/v1/incidents?status=open&limit=100"),
          api("/v1/incidents?status=closed&limit=20"),
          api("/v1/outbox/failed"),
          api("/v1/outbox/evidence"),
        ]);
        const partial = [];
        if (open.ok) state.openIncidents = open.data.incidents || [];
        else if (state.openIncidents.length) partial.push("open incidents");
        if (closed.ok) state.closedIncidents = closed.data.incidents || [];
        else if (state.closedIncidents.length) partial.push("closed incidents");
        if (failed.ok) state.failed = failed.data.alerts || [];
        else if (state.failed.length) partial.push("delivery failures");
        if (deliveries.ok) state.deliveries = deliveries.data.deliveries || [];
        else if (state.deliveries.length) partial.push("delivery evidence");
        if (partial.length) {
          state.loadError =
            "Some data could not be refreshed (" +
            partial.join(", ") +
            "). Showing the last result.";
        }
        await loadManage();
      }
      if (state.tab === "system") await loadSystem(true);
      if (withDaily) Object.keys(state.expanded).forEach((id) => loadDetail(id));
    } catch {
      state.loadError = "The server could not be reached. Showing the last result.";
    } finally {
      state.busy = false;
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
  function monitorName(id) {
    const overview = state.overview || { monitors: [], projects: [] };
    const monitor = overview.monitors.find((item) => item.id === id);
    if (monitor) return monitor.name;
    const project = overview.projects.find((item) => "test-" + item.id === id);
    return project ? "Test alert for " + project.name : id;
  }

  async function act(label, done, path, body) {
    if (state.acting) return;
    state.acting = true;
    state.message = null;
    render();
    try {
      const result = await api(path, { method: "POST", body });
      if (result.status === 401) {
        state.message = ["bad", label + " needs the operator token."];
      } else if (result.ok) {
        state.message = ["ok", done];
      } else {
        state.message = [
          "bad",
          label + " failed: " + (result.data.error || "HTTP " + result.status) + ".",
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

  function signInView() {
    return el(
      "section",
      { class: "card signin" },
      el(
        "header",
        {},
        el("h1", { text: "Watchdog" }),
        el("div", { class: "small muted", text: "by NostrMash" }),
      ),
      el(
        "div",
        { class: "body" },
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
              storeToken(token);
              refresh(true);
            },
          },
          el(
            "label",
            { class: "field" },
            "Operator or read token",
            el("input", {
              type: "password",
              name: "token",
              autocomplete: "off",
              required: true,
              spellcheck: "false",
            }),
          ),
          el("button", { class: "primary", type: "submit", text: "Sign in" }),
          el("p", {
            class: "small muted",
            text: "The token stays in this tab until you sign out or close it, and is sent only to this server.",
          }),
        ),
      ),
    );
  }

  function notificationAttentionCount() {
    const active = state.deliveries.filter(
      (row) => row && (row.state === "retrying" || row.state === "queued"),
    ).length;
    return { total: state.failed.length + active, active };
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

  /* A service can be up while its advisory feed is old. That is not a healthy shield. */
  function advisoryGap(monitor) {
    return (
      !monitor.maintenance &&
      monitor.status === "healthy" &&
      Boolean(monitor.security) &&
      monitor.security.coverage !== "complete"
    );
  }

  function advisoryLabel(security) {
    return security.errorCode || "advisories " + security.coverage;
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
    return el("div", { class: "detail-panel" }, maintenanceView(monitor), historyView(monitor));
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
          el("div", { text: ago(monitor.lastSuccessAt, Date.now()) }),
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

  function monitorRows(monitor, now) {
    const gap = advisoryGap(monitor);
    const stale = Boolean(monitor.stale) && monitor.status !== "down" && !monitor.maintenance;
    const [kind, label] = monitor.maintenance
      ? ["info", "Maintenance"]
      : stale
        ? ["warn", "Stale"]
        : gap
          ? ["warn", advisoryLabel(monitor.security)]
          : STATUS[monitor.status] || STATUS.unknown;
    const daily = state.daily[monitor.id] || {};
    const uptime = daily.uptime || {};
    const open = Boolean(state.expanded[monitor.id]);
    const rows = [
      tableRow(MONITOR_COLUMNS, [
        [
          el("span", { class: "pill " + kind, text: label }),
          gap
            ? el("div", { class: "small muted", text: "service is up" })
            : monitor.security && monitor.security.coverage !== "complete"
              ? el("div", {
                  class: "small muted",
                  text: "advisories " + monitor.security.coverage,
                })
              : null,
        ],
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
            class: "small muted mono",
            text: monitor.id + " \u00b7 " + monitor.kind + (monitor.public ? " \u00b7 public" : ""),
          }),
          monitor.maintenance
            ? el("div", {
                class: "small muted",
                text: "Maintenance until " + clock(monitor.maintenance.endsAt),
              })
            : null,
        ],
        ago(monitor.lastCheckAt, now),
        latency(monitor.latencyMs),
        bars(state.firstDay, daily.days),
        percent(uptime["30d"]),
        percent(uptime["90d"]),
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
    return true;
  }

  function monitorMatches(monitor) {
    if (!monitorMatchesKind(monitor)) return false;
    const q = state.monitorFilter.trim().toLowerCase();
    if (!q) return true;
    return (
      monitor.name.toLowerCase().includes(q) ||
      monitor.id.toLowerCase().includes(q) ||
      monitor.kind.toLowerCase().includes(q)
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
          onclick: () => navigate("monitors", "", id),
        });
      }),
    );
  }

  function operatorHealth(overview, monitors) {
    const running = monitors.filter((monitor) => monitor.enabled && !monitor.maintenance);
    const down = running.filter((monitor) => monitor.status === "down").length;
    const stale = running.filter((monitor) => monitor.stale).length;
    const scheduler = overview.scheduler || {};
    const { active } = notificationAttentionCount();
    if (!overview.monitoringEnabled) {
      return {
        kind: "warn",
        text: "Monitoring is off. Checks are not running until you enable them.",
      };
    }
    if (down > 0) {
      return {
        kind: "bad",
        text:
          down +
          " monitor" +
          (down === 1 ? " is" : "s are") +
          " down. Open Monitors to inspect checks and history.",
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
    if (overview.monitoringEnabled && scheduler.state === "stale") {
      return {
        kind: "bad",
        text: "The scheduler has not finished a successful check cycle recently. Open System for details.",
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
    if (state.operator && state.failed.length > 0) {
      return {
        kind: "warn",
        text:
          state.failed.length +
          " terminal delivery failure" +
          (state.failed.length === 1 ? "" : "s") +
          " on record.",
      };
    }
    return {
      kind: "ok",
      text: "No down monitor, open incident, or delivery problem is recorded right now.",
    };
  }

  function operatorBanner(overview, monitors) {
    const health = operatorHealth(overview, monitors);
    return el("div", {
      class: "banner " + health.kind,
      role: "status",
      text: health.text,
    });
  }

  function navBar() {
    const { tab } = currentRoute();
    const links = DASHBOARD_TABS.filter(
      ([id]) => state.operator || id === "overview" || id === "monitors",
    );
    return el(
      "nav",
      { class: "nav", "aria-label": "Sections" },
      links.map(([id, label]) => {
        const badge = navAttention(id);
        return el(
          "a",
          {
            href: "#" + id,
            class: id === tab ? "active" : "",
            "aria-current": id === tab ? "page" : null,
            onclick: (event) => {
              event.preventDefault();
              navigate(id);
            },
          },
          label,
          badge
            ? el("span", {
                class: "nav-badge " + badge.kind,
                text: String(badge.count),
              })
            : null,
        );
      }),
    );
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
    const advisory = running.filter((monitor) => advisoryGap(monitor)).length;
    const scheduler = overview.scheduler || {};
    const schedulerState = scheduler.state || "uninitialized";
    const revisionDrift =
      typeof scheduler.catalogRevision === "number" &&
      typeof scheduler.headRevision === "number" &&
      scheduler.catalogRevision !== scheduler.headRevision;
    const rows = [
      {
        kind: overview.monitoringEnabled && schedulerState === "fresh" ? "ok" : "bad",
        label: "Checks",
        detail:
          overview.monitoringEnabled && schedulerState === "fresh"
            ? "Last cycle " + ago(scheduler.successAt, overview.generatedAt)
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
              : stale > 0 || unknown > 0 || notHealthy > 0
                ? "warn"
                : "ok",
        label: "Infrastructure",
        detail:
          running.length === 0
            ? "No enabled monitor is running"
            : down > 0
              ? countPhrase(down, "monitor down", "monitors down")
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
        kind: advisory === 0 ? "ok" : "warn",
        label: "Security feeds",
        detail:
          advisory > 0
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
        kind:
          activeDelivery === 0 && state.failed.length === 0
            ? "ok"
            : activeDelivery > 0
              ? "bad"
              : "warn",
        label: "Delivery",
        detail:
          activeDelivery > 0
            ? countPhrase(
                activeDelivery,
                "alert still retrying or queued",
                "alerts still retrying or queued",
              )
            : state.failed.length
              ? countPhrase(
                  state.failed.length,
                  "terminal failure on record",
                  "terminal failures on record",
                )
              : "No delivery problems in the outbox",
      });
      rows.push({
        kind: state.openIncidents.length === 0 ? "ok" : "bad",
        label: "Incidents",
        detail:
          state.openIncidents.length === 0
            ? "Nothing open"
            : countPhrase(
                state.openIncidents.length,
                "incident needs attention",
                "incidents need attention",
              ),
      });
    }
    return el(
      "section",
      { class: "card" },
      el(
        "header",
        {},
        el("h2", { text: "Posture" }),
        revisionDrift
          ? el("span", {
              class: "pill warn",
              text: "Catalog revision drift",
            })
          : null,
      ),
      el(
        "div",
        { class: "body posture-grid" },
        rows.map((row) =>
          el(
            "button",
            {
              type: "button",
              class: "posture-item " + row.kind,
              onclick: () => {
                if (row.label === "Security feeds") navigate("security");
                else if (row.label === "Delivery") navigate("notifications");
                else if (row.label === "Incidents") navigate("incidents");
                else if (row.label === "Checks" || row.label === "Alerts") navigate("system");
                else navigate("monitors");
              },
            },
            el("span", { class: "pill " + row.kind, text: row.label }),
            el("p", { class: "small", text: row.detail }),
          ),
        ),
      ),
    );
  }

  function exceptionsSection(overview, monitors) {
    const groups = [];
    function group(key, kind, title, action) {
      let found = null;
      for (const item of groups) {
        if (item.key === key) found = item;
      }
      if (!found) {
        found = { key: key, kind: kind, title: title, details: [], action: action };
        groups.push(found);
      }
      if (kind === "bad") found.kind = "bad";
      return found;
    }
    const running = monitors.filter((monitor) => monitor.enabled && !monitor.maintenance);
    for (const monitor of running) {
      if (monitor.status === "down") {
        group(monitor.id, "bad", monitor.name, () => navigate("monitors", monitor.id)).details.push(
          "Down. Last check " +
            ago(monitor.lastCheckAt, overview.generatedAt) +
            (monitor.errorClass ? ". " + monitor.errorClass : "") +
            ".",
        );
      } else if (monitor.stale) {
        group(monitor.id, "warn", monitor.name, () =>
          navigate("monitors", monitor.id),
        ).details.push("No recent check inside its window.");
      } else if (advisoryGap(monitor)) {
        group(monitor.id, "warn", monitor.name, () => navigate("security")).details.push(
          advisoryLabel(monitor.security) + ". The service may still be up.",
        );
      }
    }
    if (state.operator) {
      for (const incident of state.openIncidents) {
        const item = group(
          incident.monitorId,
          incident.severity === "critical" ? "bad" : "warn",
          monitorName(incident.monitorId),
          () => navigate("incidents"),
        );
        item.details.push("Open incident. " + (incident.openReason || incident.kind));
      }
      for (const alert of state.failed.slice(0, 5)) {
        group(alert.monitorId, "bad", monitorName(alert.monitorId), () =>
          navigate("notifications"),
        ).details.push(
          "Delivery failed for " +
            (alert.destination || "a destination") +
            ": " +
            (typeof alert.lastError === "string" ? alert.lastError : "terminal failure") +
            ".",
        );
      }
    }
    const scheduler = overview.scheduler || {};
    if (overview.monitoringEnabled && scheduler.state === "stale") {
      group("scheduler", "bad", "Watchdog scheduler is stale", () =>
        navigate("system"),
      ).details.push(
        "Last successful cycle " + ago(scheduler.successAt, overview.generatedAt) + ".",
      );
    }
    if (!overview.monitoringEnabled) {
      group("monitoring", "warn", "Monitoring is disabled", () => navigate("system")).details.push(
        "Checks are not running on this installation.",
      );
    }
    if (groups.length === 0) {
      return el(
        "section",
        { class: "card" },
        el("header", {}, el("h2", { text: "Needs attention" })),
        el("p", {
          class: "empty",
          text: "Nothing needs attention. No open incident, stale check, or delivery failure is recorded.",
        }),
      );
    }
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: "Needs attention (" + groups.length + ")" })),
      el(
        "div",
        { class: "body exception-list" },
        groups.map((item) =>
          el(
            "div",
            { class: "exception " + item.kind },
            el("strong", { text: item.title }),
            item.details.map((detail) => el("p", { class: "small muted", text: detail })),
            el("button", {
              type: "button",
              class: "link",
              text: "Investigate",
              onclick: item.action,
            }),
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
    const cards = [];
    for (const monitor of overview.monitors) {
      if (!monitor.security) continue;
      const sec = monitor.security;
      const stale = sec.advisoriesStale || sec.releasesStale || sec.coverage !== "complete";
      cards.push(
        el(
          "article",
          { class: "vendor" },
          el(
            "div",
            { class: "row" },
            el("strong", { class: "grow", text: monitor.name }),
            el("span", {
              class: "pill " + (sec.coverage === "complete" && !stale ? "ok" : "warn"),
              text: sec.coverage || "unknown",
            }),
          ),
          el(
            "div",
            { class: "facts" },
            el(
              "div",
              {},
              el("div", { class: "small muted", text: "Releases" }),
              el("div", { text: ago(sec.releasesCheckedAt, overview.generatedAt) }),
            ),
            el(
              "div",
              {},
              el("div", { class: "small muted", text: "Advisories" }),
              el("div", { text: ago(sec.advisoriesCheckedAt, overview.generatedAt) }),
            ),
          ),
          el("p", { class: "small muted", text: securityNote(sec) }),
        ),
      );
    }
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: "Vendor security" })),
      el("p", {
        class: "small muted body-pad",
        text: "Incomplete advisory coverage is not a clean security bill of health. Distinguish a vendor concern from Watchdog failing to fetch advisories.",
      }),
      cards.length === 0
        ? el("p", { class: "empty", text: "No vendor security monitor is configured." })
        : el("div", { class: "body exception-list" }, cards),
    );
  }

  function systemExtras(now) {
    if (!state.operator) return null;
    const system = state.system;
    if (!system)
      return el("p", { class: "muted", text: "Loading transport and heartbeat details\u2026" });
    const projects = (system.transports && system.transports.projects) || [];
    const diagnostics = (system.diagnostics && system.diagnostics.monitors) || [];
    const hearts = diagnostics.filter((monitor) => monitor.heartbeat);
    return el(
      "div",
      {},
      system.error ? notice("warn", system.error) : null,
      el(
        "section",
        { class: "card" },
        el("header", {}, el("h2", { text: "Transports" })),
        projects.length === 0
          ? el("p", { class: "empty", text: "No transport evidence is stored." })
          : el(
              "div",
              { class: "body exception-list" },
              projects.map((project) => {
                const deliveries = project.latestDeliveries || [];
                const sample = project.sampleStatus ? "Sample " + project.sampleStatus + "." : "";
                return el(
                  "div",
                  { class: "exception" },
                  el("strong", { text: project.projectId || project.name || "Project" }),
                  sample ? el("p", { class: "small muted", text: sample }) : null,
                  deliveries.length === 0
                    ? el("p", {
                        class: "small muted",
                        text: "No recorded delivery for this project.",
                      })
                    : deliveries.map((row) =>
                        el("p", {
                          class: "small",
                          text:
                            (row.destination || "destination") +
                            ": " +
                            (row.state || "unknown") +
                            (typeof row.updatedAt === "number"
                              ? ", " + ago(row.updatedAt, now)
                              : "") +
                            ".",
                        }),
                      ),
                );
              }),
            ),
      ),
      el(
        "section",
        { class: "card" },
        el("header", {}, el("h2", { text: "Heartbeats" })),
        hearts.length === 0
          ? el("p", { class: "empty", text: "No signed heartbeat monitor is enabled." })
          : el(
              "div",
              { class: "body exception-list" },
              hearts.map((monitor) =>
                el(
                  "div",
                  { class: "exception" },
                  el("strong", { text: monitor.id }),
                  el("p", {
                    class: "small muted",
                    text:
                      "Last heartbeat " +
                      ago(monitor.heartbeat.receivedAt, now) +
                      ". Progress changed " +
                      ago(monitor.heartbeat.progressChangedAt, now) +
                      ".",
                  }),
                ),
              ),
            ),
      ),
    );
  }

  function systemPanel(overview) {
    const now = overview.generatedAt;
    return el(
      "div",
      {},
      schedulerCard(overview, now),
      systemExtras(now),
      el(
        "section",
        { class: "card" },
        el("header", {}, el("h2", { text: "Installation" })),
        el(
          "div",
          { class: "body" },
          el("p", {
            class: "small",
            text:
              "Checks " +
              (overview.monitoringEnabled ? "enabled" : "disabled") +
              ". Alerts " +
              (overview.alertsEnabled ? "enabled" : "disabled") +
              ". History " +
              (overview.recording ? "recorded" : "not recorded") +
              ".",
          }),
          el("p", {
            class: "small muted",
            text: "Dashboard data generated " + clock(now) + ".",
          }),
        ),
      ),
    );
  }

  function monitorsCard(overview) {
    const rows = [];
    for (const project of overview.projects) {
      const monitors = overview.monitors
        .filter((monitor) => monitor.projectId === project.id && monitorMatches(monitor))
        .sort(
          (left, right) =>
            monitorRank(left) - monitorRank(right) || left.name.localeCompare(right.name),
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
            placeholder: "Name, id, or kind",
            oninput: (event) => {
              state.monitorFilter = event.target.value;
              const params = new URLSearchParams();
              if (state.monitorFilterKind !== "all") params.set("state", state.monitorFilterKind);
              if (state.monitorFilter) params.set("q", state.monitorFilter);
              const query = params.toString();
              location.hash = "monitors" + (query ? "?" + query : "");
            },
          }),
        ),
      ),
      rows.length === 0
        ? el("p", { class: "empty", text: "No monitor matches this filter." })
        : table(MONITOR_COLUMNS, rows),
    );
  }

  function incidentView(incident, now) {
    const minutes = state.silence[incident.id] || SILENCE_CHOICES[0][0];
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
          text: incident.kind + ", open for " + duration(now - incident.openedAt),
        }),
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
          text:
            row.destination +
            ": " +
            ((row.words || []).map(wordLabel).join(", ") || row.state || "unknown"),
        }),
      ),
    );
  }

  function schedulerCard(overview, now) {
    const scheduler = overview.scheduler || {};
    const stateName = scheduler.state || "uninitialized";
    const pill = stateName === "fresh" ? "ok" : stateName === "stale" ? "bad" : "warn";
    const revision =
      typeof scheduler.catalogRevision === "number"
        ? "Catalog revision " + scheduler.catalogRevision + " ran"
        : "No stored catalog revision on the latest check";
    const head =
      typeof scheduler.headRevision === "number"
        ? "Published revision " + scheduler.headRevision
        : "No published catalog revision";
    const error = scheduler.error ? " Last error " + scheduler.error + "." : "";
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: "Scheduler" })),
      el(
        "div",
        { class: "body" },
        el(
          "div",
          { class: "row" },
          el("span", { class: "pill " + pill, text: stateName }),
          el("span", {
            class: "small",
            text:
              "Last success " +
              ago(scheduler.successAt, now) +
              ". " +
              revision +
              ". " +
              head +
              "." +
              error,
          }),
        ),
      ),
    );
  }

  function timelineCard(now) {
    const incidents = state.openIncidents.concat(state.closedIncidents);
    if (incidents.length === 0) return null;
    const start = now - 30 * DAY;
    const span = 30 * DAY;
    const names = [];
    for (const incident of incidents) {
      const name = monitorName(incident.monitorId);
      if (names.indexOf(name) === -1) names.push(name);
    }
    const width = 640;
    const label = 168;
    const rowHeight = 24;
    const height = names.length * rowHeight + 24;
    const marks = [
      svgEl("text", { x: String(label), y: String(height - 4), class: "axis" }, utcDate(start)),
      svgEl(
        "text",
        { x: String(label + (width - label) / 2), y: String(height - 4), class: "axis" },
        utcDate(start + span / 2),
      ),
      svgEl("text", { x: String(width - 72), y: String(height - 4), class: "axis" }, "Today"),
    ];
    names.forEach((name, index) => {
      marks.push(svgEl("text", { x: "0", y: String(index * rowHeight + 16), class: "axis" }, name));
    });
    for (const incident of incidents) {
      const end = typeof incident.closedAt === "number" ? incident.closedAt : now;
      if (end < start || incident.openedAt > now) continue;
      const opened = Math.max(incident.openedAt, start);
      const x = label + ((opened - start) / span) * (width - label);
      const bar = Math.max(((Math.min(end, now) - opened) / span) * (width - label), 3);
      const lane = names.indexOf(monitorName(incident.monitorId));
      marks.push(
        svgEl("rect", {
          x: x.toFixed(1),
          y: lane * rowHeight + 6,
          width: bar.toFixed(1),
          height: 12,
          rx: 2,
          fill: incident.status === "open" ? "var(--bad)" : "var(--ok)",
        }),
      );
    }
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: "Incident timeline" })),
      el(
        "div",
        { class: "body" },
        svgEl(
          "svg",
          {
            class: "chart",
            viewBox: "0 0 " + width + " " + height,
            role: "img",
            "aria-label":
              "Incidents over the last 30 days, one lane per monitor. Open incidents are marked in the outage colour.",
          },
          marks,
        ),
        el("p", {
          class: "small muted",
          text: "Last 30 days. A red bar is still open. A green bar has closed. The recent incidents table lists each one.",
        }),
      ),
    );
  }

  function deliveryRowKind(row) {
    const stateName = row.state || "";
    if (stateName === "retrying" || stateName === "queued") return "bad";
    if (stateName === "failed" || stateName === "dead_letter") return "bad";
    if (stateName === "relay_accepted") return "ok";
    return "warn";
  }

  function deliveryVisible(row) {
    const filter = state.deliveryFilter;
    const kind = deliveryRowKind(row);
    if (filter === "all") return true;
    if (filter === "problem") return kind === "bad";
    if (filter === "accepted") return kind === "ok";
    return true;
  }

  function deliveryCard() {
    const failedIds = {};
    const seen = {};
    for (const alert of state.failed) failedIds[alert.id] = alert;
    for (const row of state.deliveries) seen[row.id] = true;
    const orphans = state.failed
      .filter((alert) => !seen[alert.id])
      .map((alert) => ({
        id: alert.id,
        monitorId: alert.monitorId,
        destination: alert.destination,
        state: "failed",
        words: ["failed"],
        updatedAt: 0,
      }));
    const sorted = state.deliveries
      .concat(orphans)
      .filter(deliveryVisible)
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
            ["accepted", "Accepted"],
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
        text: "Stored delivery words for each destination. Queued and retrying rows still need a successful hand-off. Relay acceptance is not phone delivery.",
      }),
      sorted.length === 0
        ? el("p", { class: "empty", text: "No delivery is stored in the outbox." })
        : el(
            "div",
            { class: "body delivery-list" },
            sorted.map((row) => {
              const meta =
                (row.destination || "destination") +
                (typeof row.updatedAt === "number" ? " \u00b7 " + clock(row.updatedAt) : "");
              return el(
                "div",
                { class: "delivery-row" },
                el("span", {
                  class: "pill " + deliveryRowKind(row),
                  text: (row.words || []).map(wordLabel).join(", ") || row.state || "unknown",
                }),
                el(
                  "div",
                  { class: "grow small" },
                  el("button", {
                    type: "button",
                    class: "link",
                    text: monitorName(row.monitorId),
                    onclick: () => navigate("monitors", row.monitorId),
                  }),
                  el("span", { class: "muted", text: " \u00b7 " + meta }),
                ),
                failedIds[row.id]
                  ? el("button", {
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
                    })
                  : null,
              );
            }),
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
      state.openIncidents.length === 0
        ? el("p", { class: "empty", text: "No incident is open." })
        : filtered.length === 0
          ? el("p", {
              class: "empty",
              text: "No open incident matches this filter.",
            })
          : el(
              "div",
              { class: "body incident-list" },
              filtered.map((incident) => incidentView(incident, now)),
            ),
    );
  }

  function closedIncidentsCard() {
    if (state.closedIncidents.length === 0) return null;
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
      else if (result.ok) state.manage.note = done;
      else if (!state.manage.note) {
        state.manage.note = (result.data && result.data.error) || "The change was rejected.";
      }
    } catch {
      state.manage.note = "The server could not be reached.";
    }
    try {
      await refresh(false);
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

  function manageField(key, label) {
    return el(
      "label",
      { class: "field" },
      label,
      el("input", {
        "data-key": "manage:" + key,
        type: "text",
        autocomplete: "off",
        value: state.manage.draft[key] || "",
        oninput: (event) => {
          state.manage.draft[key] = event.target.value;
        },
      }),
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

  function manageCard() {
    const layer = state.manage.layer || { projects: [], monitors: [], removedMonitors: [] };
    const projects = Array.isArray(layer.projects) ? layer.projects : [];
    const monitors = Array.isArray(layer.monitors) ? layer.monitors : [];
    const removed = Array.isArray(layer.removedMonitors) ? layer.removedMonitors : [];
    const draft = state.manage.draft;
    return el(
      "section",
      { class: "card" },
      el("header", {}, el("h2", { text: "Catalog" })),
      el("p", {
        class: "small muted",
        text: "Ordinary checks stay paused until the recipient has joined and a push token is ready. Resume is refused until then. A conflict reloads the current revision and tries once.",
      }),
      state.manage.error
        ? notice(
            "warn",
            state.manage.error === "seal_unconfigured"
              ? "The catalog seal key is not configured, so projects and credentials cannot be read or changed."
              : "The catalog could not be read (" + state.manage.error + ").",
          )
        : null,
      state.manage.note ? notice("warn", state.manage.note) : null,
      projects.length === 0
        ? el("p", { class: "empty", text: "No operator project is saved." })
        : projects.map((project) =>
            el("div", {
              class: "small",
              text: project.name + " \u00b7 " + project.id,
            }),
          ),
      el(
        "div",
        { class: "row" },
        manageField("projectId", "Project id"),
        manageField("projectName", "Project name"),
        el("button", {
          type: "button",
          text: "Save project",
          disabled: state.acting,
          onclick: () =>
            manageChange(
              "/v1/operator/projects",
              {
                id: (draft.projectId || "").trim(),
                name: (draft.projectName || "").trim(),
              },
              "Project saved. An existing project with the same name is left as it is.",
            ),
        }),
      ),
      monitors.map((monitor) =>
        el(
          "div",
          { class: "row" },
          el("span", {
            class: "grow",
            text: monitor.name + " \u00b7 " + monitor.id + " \u00b7 " + monitor.project,
          }),
          el("button", {
            type: "button",
            text: "Pause",
            disabled: state.acting,
            onclick: () =>
              manageChange(
                "/v1/operator/monitors/pause",
                { id: monitor.id },
                "Monitor paused. Ordinary checks stay off.",
              ),
          }),
          el("button", {
            type: "button",
            text: "Resume",
            disabled: state.acting,
            onclick: () =>
              manageChange(
                "/v1/operator/monitors/resume",
                { id: monitor.id },
                "Monitor resumed. Ordinary checks start on the next cycle.",
              ),
          }),
          el("button", {
            type: "button",
            text: "Edit",
            disabled: state.acting,
            onclick: () => {
              draft.monitorId = monitor.id;
              draft.monitorProject = monitor.project || "";
              draft.monitorName = monitor.name || "";
              draft.monitorUrl = monitor.url || "";
              render();
            },
          }),
          el("button", {
            type: "button",
            class: "danger",
            text: "Remove",
            disabled: state.acting,
            onclick: () =>
              askConfirm(
                "Remove " + monitor.name,
                "Stored checks for this id stay available as history. Ordinary checks stop.",
                "Remove",
                () =>
                  manageChange(
                    "/v1/operator/monitors/remove",
                    { id: monitor.id },
                    "Monitor removed. Stored checks for this id stay available as history.",
                  ),
              ),
          }),
        ),
      ),
      el(
        "div",
        { class: "row" },
        manageField("monitorId", "Monitor id"),
        manageProjectField("monitorProject", "Project"),
        manageField("monitorName", "Monitor name"),
        manageField("monitorUrl", "HTTPS URL"),
        el("button", {
          type: "button",
          text: "Save monitor",
          disabled: state.acting,
          onclick: () => {
            const id = (draft.monitorId || "").trim();
            const url = (draft.monitorUrl || "").trim();
            const secure = "https:" + "//";
            if (!/^[a-z][a-z0-9-]{0,63}$/.test(id)) {
              state.manage.note =
                "A monitor id starts with a letter and then uses lowercase letters, digits and hyphens.";
              render();
              return;
            }
            if (url && url.indexOf(secure) !== 0) {
              state.manage.note = "The monitor address has to use HTTPS.";
              render();
              return;
            }
            const existing = monitors.some((monitor) => monitor.id === id);
            return manageChange(
              existing ? "/v1/operator/monitors/edit" : "/v1/operator/monitors",
              {
                id: id,
                project: (draft.monitorProject || "").trim(),
                name: (draft.monitorName || "").trim(),
                url: url,
              },
              existing
                ? "Monitor updated. A paused monitor stays paused."
                : "Monitor saved and paused until configuration is ready.",
            );
          },
        }),
      ),
      el("h3", { text: "Credentials" }),
      state.manage.credentials.length === 0
        ? el("p", { class: "empty", text: "No credential is stored." })
        : state.manage.credentials.map((row) =>
            el("div", {
              class: "small",
              text:
                (row.projectId || "") +
                " \u00b7 " +
                (row.purpose || "") +
                " \u00b7 " +
                (row.usable ? "usable" : "not usable") +
                " \u00b7 " +
                (row.id || ""),
            }),
          ),
      el("h3", { text: "Notification route" }),
      el(
        "div",
        { class: "row" },
        manageProjectField("routeProject", "Project"),
        manageField("recipient", "Recipient public key"),
        manageField("groupName", "Group name"),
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
              },
              "Notification route saved. Direct conversation is the default.",
            ),
        }),
      ),
      el("h3", { text: "Group roster" }),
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
    );
  }

  function tabPanels(overview) {
    const enabled = overview.monitors.filter((monitor) => monitor.enabled);
    const tab = state.tab;
    if (tab === "overview") {
      return [
        operatorBanner(overview, enabled),
        postureSection(overview, enabled),
        exceptionsSection(overview, enabled),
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
    if (tab === "admin" && state.operator) {
      return [
        manageCard(),
        el("p", { class: "small pad" }, el("a", { href: "/setup", text: "Set up a project" })),
      ];
    }
    return [
      operatorBanner(overview, enabled),
      postureSection(overview, enabled),
      exceptionsSection(overview, enabled),
    ];
  }

  function installationPills(overview) {
    const checks = overview.monitoringEnabled ? "Checks on" : "Checks off";
    const alerts = overview.alertsEnabled ? "Alerts on" : "Alerts off";
    return el(
      "div",
      { class: "row installation-pills" },
      el("span", {
        class: "pill plain " + (overview.monitoringEnabled ? "ok" : "warn"),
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
      { class: "dashboard-main", id: "dashboard-main", "aria-busy": "true" },
      el("div", { class: "topbar" }, el("h1", { text: "Watchdog" })),
      el("div", { class: "skeleton skeleton-nav" }),
      el("div", { class: "skeleton skeleton-banner" }),
      el("div", { class: "skeleton skeleton-card" }),
      el("div", { class: "skeleton skeleton-card" }),
      el("p", { class: "muted small", role: "status", text: "Loading dashboard\u2026" }),
    );
  }

  function dashboardView() {
    const overview = state.overview;
    const children = [
      el(
        "div",
        { class: "topbar" },
        el(
          "div",
          { class: "grow" },
          el("h1", { text: "Watchdog" }),
          el("div", {
            class: "small muted",
            text:
              "by NostrMash · Updated " +
              ago(overview.generatedAt, Date.now()) +
              " (" +
              clock(overview.generatedAt) +
              ")",
          }),
          installationPills(overview),
        ),
        state.busy ? el("span", { class: "small muted", text: "Refreshing\u2026" }) : null,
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
      navBar(),
    ];
    if (state.loadError) {
      children.push(el("p", { class: "notice warn", role: "alert", text: state.loadError }));
    }
    if (state.message) {
      children.push(notice(state.message[0] + " pinned", state.message[1]));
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
      "main",
      {
        class: "dashboard-main",
        id: "dashboard-main",
      },
      children,
    );
  }

  function confirmDialog() {
    const pending = state.confirm;
    if (!pending) return null;
    return el(
      "dialog",
      { id: "confirm-dialog", class: "confirm" },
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
    if (state.confirm && dialog && !dialog.open) dialog.showModal();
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

  const SETUP_KEY = "watchdog.setup";
  const SETUP_STEPS = [
    ["project", "Project"],
    ["target", "Target"],
    ["check", "Check"],
    ["sender", "Sender"],
    ["recipient", "Recipient"],
    ["conversation", "Conversation"],
    ["acceptance", "Acceptance"],
    ["test", "Test alert"],
    ["enable", "Monitoring"],
  ];

  function readProgress() {
    try {
      const raw = sessionStorage.getItem(SETUP_KEY);
      const parsed = raw ? JSON.parse(raw) : {};
      return parsed && typeof parsed === "object" ? parsed : {};
    } catch {
      return {};
    }
  }

  function writeProgress(progress) {
    try {
      sessionStorage.setItem(SETUP_KEY, JSON.stringify(progress));
    } catch {
      /* The server catalog remains the record if this tab cannot store one. */
    }
  }

  function startSetup() {
    const remembered = readProgress();
    const requested = new URLSearchParams(location.search).get("project") || "";
    const box = {
      token: storedToken(),
      revision: null,
      note: "",
      noteKind: "",
      status: null,
      step: "project",
      projectId: requested || remembered.projectId || "",
      fields: {},
      alertId: "",
      polling: 0,
      override: false,
      busy: false,
      focusStep: false,
    };
    function remember(extra) {
      const saved = readProgress();
      writeProgress(
        Object.assign({}, saved, { projectId: box.projectId, revision: box.revision }, extra || {}),
      );
    }
    function field(key, label, type, extra) {
      const id = "setup-" + key;
      return el(
        "label",
        { class: "field", for: id },
        label,
        el(
          "input",
          Object.assign(
            {
              id: id,
              "data-key": key,
              type: type || "text",
              autocomplete: "off",
              spellcheck: "false",
              value: box.fields[key] || "",
              oninput: (event) => {
                box.fields[key] = event.target.value;
                if (key === "nsec" || key === "token") return;
                const saved = readProgress();
                const draft = Object.assign({}, saved.draft || {});
                draft[key] = event.target.value;
                writeProgress(
                  Object.assign({}, saved, {
                    projectId: box.projectId,
                    revision: box.revision,
                    draft: draft,
                  }),
                );
              },
            },
            extra || {},
          ),
        ),
      );
    }
    function value(key) {
      return (box.fields[key] || "").trim();
    }
    function integer(key, fallback) {
      const parsed = Number(value(key));
      return Number.isFinite(parsed) ? Math.trunc(parsed) : fallback;
    }
    function rank(name) {
      return SETUP_STEPS.findIndex((item) => item[0] === name);
    }
    function furthest(status) {
      if (!status || status.project !== true) return "project";
      if (status.target !== true) return "target";
      if (status.thresholdsSet !== true) return "check";
      if (status.sender !== true) return "sender";
      if (status.recipient !== true) return "recipient";
      if (status.join === "invitation_cancelled") return "acceptance";
      if (status.conversationAuthority !== "established") return "conversation";
      if (status.join !== "joined" || status.recipientTokenReady !== true) return "acceptance";
      const test = status.test || {};
      if (test.relay !== "accepted" || test.push !== "accepted") return "test";
      return "enable";
    }
    function fillFields(status) {
      const saved = readProgress();
      const draft = saved.revision === box.revision && saved.draft ? saved.draft : {};
      const pick = (key, server) =>
        draft[key] !== undefined && String(draft[key]) !== "" ? String(draft[key]) : server || "";
      box.fields.project = box.projectId || "";
      box.fields.name = pick("name", status && status.projectName);
      box.fields.monitor = pick("monitor", status && status.monitorId);
      box.fields.monitorName = pick("monitorName", status && status.monitorName);
      box.fields.url = pick("url", status && status.url);
      box.fields.interval = pick("interval", String((status && status.intervalSeconds) || 60));
      box.fields.failure = pick("failure", String((status && status.failureThreshold) || 2));
      box.fields.recovery = pick("recovery", String((status && status.recoveryThreshold) || 2));
      box.fields.recipient = pick("recipient", status && status.recipientKey);
      box.fields.groupName = pick("groupName", status && status.groupName);
      box.fields.conversation = pick("conversation", (status && status.conversation) || "direct");
      if (box.fields.conversation !== "group") box.fields.conversation = "direct";
    }
    async function loadStatus(discardDraft) {
      state.token = box.token;
      if (!box.projectId) {
        box.status = null;
        return;
      }
      let catalog;
      let status;
      try {
        catalog = await api("/v1/operator/catalog");
        status = await api("/v1/operator/onboarding?project=" + encodeURIComponent(box.projectId));
      } catch {
        box.note = "The server could not be reached. Nothing was changed.";
        box.noteKind = "warn";
        return;
      }
      if (catalog.ok && typeof catalog.data.revision === "number") {
        box.revision = catalog.data.revision;
      }
      if (!status.ok) {
        box.note = (status.data && status.data.error) || "The project could not be read.";
        box.noteKind = "bad";
        return;
      }
      if (discardDraft) {
        const saved = readProgress();
        writeProgress({
          projectId: box.projectId,
          revision: box.revision,
          alertId: saved.alertId || "",
          alertSender: saved.alertSender || "",
          alertRecipient: saved.alertRecipient || "",
        });
      }
      box.status = status.data;
      fillFields(status.data);
      const saved = readProgress();
      if (
        !status.data.testAlertId &&
        saved.alertId &&
        saved.alertSender === status.data.senderCredential &&
        saved.alertRecipient === status.data.recipientKey
      ) {
        const bound = await call(
          "/v1/operator/setup/test",
          { project: box.projectId, alertId: saved.alertId },
          true,
        );
        if (bound.ok) {
          const again = await api(
            "/v1/operator/onboarding?project=" + encodeURIComponent(box.projectId),
          );
          if (again.ok) {
            box.status = again.data;
            if (typeof again.data.revision === "number") box.revision = again.data.revision;
          }
        }
      }
    }
    async function call(path, body, quiet) {
      state.token = box.token;
      let result;
      try {
        result = await api(path, {
          method: "POST",
          body: Object.assign({ expectedRevision: box.revision }, body),
        });
      } catch {
        box.note = "The server could not be reached. Nothing was changed.";
        box.noteKind = "warn";
        return { ok: false, status: 0, data: {} };
      }
      if (result.status === 409) {
        if (!quiet) {
          box.note =
            "The catalog changed in another session. This page is showing that revision. The edit was not applied.";
          box.noteKind = "warn";
          await loadStatus(true);
        }
        return result;
      }
      if (!result.ok) {
        box.note = (result.data && result.data.error) || "The change was rejected.";
        box.noteKind = "bad";
      } else if (!quiet) {
        box.note = "";
        box.noteKind = "";
      }
      if (result.data && typeof result.data.revision === "number") {
        box.revision = result.data.revision;
      }
      return result;
    }
    async function advance(result) {
      if (!result.ok) return draw();
      await loadStatus(true);
      box.step = furthest(box.status);
      box.focusStep = true;
      draw();
    }
    function phaseWord(value, overall) {
      if (
        value === "relay_accepted" ||
        value === "push_trigger_accepted" ||
        value === "accepted" ||
        value === "message_accepted" ||
        value === "published"
      ) {
        return "accepted";
      }
      // A relay-accepted message whose push trigger settled as unobservable
      // is accepted. The server uses the same rule for the onboarding words.
      if (
        (value === "unobservable" || value === "push_unobservable") &&
        overall === "relay_accepted"
      ) {
        return "accepted";
      }
      if (
        overall === "failed" ||
        value === "failed" ||
        value === "rejected" ||
        value === "terminal_failure"
      ) {
        return "failed";
      }
      if (value || overall === "queued" || overall === "retrying" || overall === "relay_accepted") {
        return "waiting";
      }
      return "not sent";
    }
    function pushWord(message, push, overall) {
      const messageReady =
        message === "relay_accepted" ||
        message === "push_trigger_accepted" ||
        message === "accepted" ||
        message === "message_accepted" ||
        message === "published";
      if (messageReady && (push === "unobservable" || push === "push_unobservable")) {
        return "accepted";
      }
      return phaseWord(push, overall);
    }
    function shownPhase(word) {
      if (word === "not_sent" || !word) return "not sent";
      return word;
    }
    function deliveryLines() {
      const test = (box.status && box.status.test) || {};
      // The onboarding payload is the acceptance record. A raw outbox row
      // still says "unobservable" after that push has settled.
      if (test.relay || test.push) {
        return { relay: shownPhase(test.relay), push: shownPhase(test.push) };
      }
      const row = box.delivery || {};
      return {
        relay: phaseWord(row.messageState, row.state),
        push: pushWord(row.messageState, row.pushState, row.state),
      };
    }
    function stopPoll() {
      if (!box.polling) return;
      clearInterval(box.polling);
      box.polling = 0;
    }
    async function refreshDelivery() {
      const id = (box.status && box.status.testAlertId) || box.alertId;
      if (!id) return;
      try {
        const row = await api("/v1/outbox/" + encodeURIComponent(id));
        if (row.ok) box.delivery = row.data;
        const status = await api(
          "/v1/operator/onboarding?project=" + encodeURIComponent(box.projectId),
        );
        if (status.ok) box.status = status.data;
      } catch {
        box.note = "The server could not be reached. The test alert was not sent again.";
        box.noteKind = "warn";
      }
      const next = furthest(box.status);
      if (box.step === "test" && rank(next) > rank(box.step)) {
        box.step = next;
        box.focusStep = true;
      }
      draw();
    }
    function armPoll() {
      if (box.polling) return;
      box.polling = setInterval(() => {
        if (box.step !== "test") {
          stopPoll();
          return;
        }
        refreshDelivery();
      }, 3000);
    }
    function monitorBody(thresholdsSet) {
      const status = box.status || {};
      return {
        id: value("monitor") || status.monitorId,
        project: box.projectId,
        name: value("monitorName") || status.monitorName,
        url: value("url") || status.url,
        intervalSeconds: thresholdsSet ? integer("interval", 60) : status.intervalSeconds || 60,
        failureThreshold: thresholdsSet ? integer("failure", 2) : status.failureThreshold || 2,
        recoveryThreshold: thresholdsSet ? integer("recovery", 2) : status.recoveryThreshold || 2,
        thresholdsSet: thresholdsSet,
      };
    }
    async function saveProject() {
      if (box.busy) return;
      box.busy = true;
      box.projectId = value("project");
      const result = await call("/v1/operator/projects", {
        id: box.projectId,
        name: value("name"),
      });
      box.busy = false;
      await advance(result);
    }
    async function saveTarget() {
      if (box.busy) return;
      box.busy = true;
      const path =
        box.status && box.status.target ? "/v1/operator/monitors/edit" : "/v1/operator/monitors";
      const result = await call(path, monitorBody(false));
      box.busy = false;
      await advance(result);
    }
    async function saveCheck() {
      if (box.busy) return;
      box.busy = true;
      const path =
        box.status && box.status.target ? "/v1/operator/monitors/edit" : "/v1/operator/monitors";
      const result = await call(path, monitorBody(true));
      box.busy = false;
      await advance(result);
    }
    async function generateSender() {
      if (box.busy) return;
      box.busy = true;
      const result = await call("/v1/operator/credentials/generate", {
        project: box.projectId,
        purpose: "nostr_sender",
        attach: true,
        operationId: "setup:" + box.projectId + ":sender",
      });
      box.busy = false;
      if (result.ok && result.data && result.data.reused === true) {
        box.note = "The existing sender was kept.";
        box.noteKind = "";
      } else if (result.ok) {
        box.note = "A dedicated sender is ready. Its private key stays on this server.";
        box.noteKind = "";
      }
      if (result.ok) {
        await loadStatus(true);
        box.step = furthest(box.status);
        box.focusStep = true;
      }
      draw();
    }
    async function importSender() {
      if (box.busy) return;
      box.busy = true;
      const secret = value("nsec");
      box.fields.nsec = "";
      const result = await call("/v1/operator/credentials/import", {
        project: box.projectId,
        purpose: "nostr_sender",
        sender: secret,
        attach: true,
      });
      box.busy = false;
      if (result.ok) {
        box.note =
          "The dedicated sender was imported. The private key is not shown again. A previous test no longer counts.";
        box.noteKind = "";
        await loadStatus(true);
        box.step = furthest(box.status);
        box.focusStep = true;
      }
      draw();
    }
    async function saveRoute() {
      const conversation = box.fields.conversation === "group" ? "group" : "direct";
      return call("/v1/operator/routes", {
        project: box.projectId,
        recipient: value("recipient"),
        conversation: conversation,
        groupName: conversation === "group" ? value("groupName") : "",
      });
    }
    async function saveRecipient() {
      if (box.busy) return;
      box.busy = true;
      const result = await saveRoute();
      box.busy = false;
      await advance(result);
    }
    async function establish() {
      if (box.busy) return;
      if (box.status && box.status.join === "invitation_cancelled") {
        box.note =
          "The invitation was cancelled. Setup does not open another conversation. Ordinary alerts stay paused.";
        box.noteKind = "warn";
        draw();
        return;
      }
      box.busy = true;
      const saved = await saveRoute();
      if (!saved.ok) {
        box.busy = false;
        draw();
        return;
      }
      await loadStatus(true);
      const mode = box.status && box.status.conversation === "group" ? "group" : "direct";
      let opened;
      try {
        opened = await api("/v1/diagnostics/marmot/onboard", {
          method: "POST",
          body: {
            projectId: box.projectId,
            operationId:
              mode === "group" ? "initial:" + box.projectId + ":group" : "initial:" + box.projectId,
            replace: false,
          },
        });
      } catch {
        box.busy = false;
        box.note = "The server could not be reached. The conversation was not opened.";
        box.noteKind = "warn";
        draw();
        return;
      }
      await loadStatus(false);
      box.busy = false;
      const authority = box.status && box.status.conversationAuthority;
      if (!opened.ok || (opened.data && opened.data.connected === false)) {
        box.note =
          mode === "group"
            ? "The authority did not establish the group. A group saved only here is not ready. Ordinary alerts stay paused."
            : "The authority did not establish the conversation. Ordinary alerts stay paused.";
        box.noteKind = "warn";
      } else if (authority === "local_only") {
        box.note =
          "A group is saved only on this server. The authority has not established it. Ordinary alerts stay paused.";
        box.noteKind = "warn";
      } else if (authority === "established") {
        box.note =
          "The conversation is established on the authority. Ask the recipient to accept it in WhiteNoise.";
        box.noteKind = "";
      } else if (authority === "cancelled") {
        box.note =
          "The invitation was cancelled. Setup does not open another conversation. Ordinary alerts stay paused.";
        box.noteKind = "warn";
      } else {
        box.note =
          "The authority was asked. It has not confirmed the conversation yet. Ordinary alerts stay paused.";
        box.noteKind = "warn";
      }
      box.step = furthest(box.status);
      box.focusStep = true;
      draw();
    }
    async function sendTest() {
      if (box.busy) return;
      box.busy = true;
      let result;
      try {
        result = await api("/v1/diagnostics/test-alert", {
          method: "POST",
          body: { projectId: box.projectId, transport: "marmot" },
        });
      } catch {
        box.busy = false;
        box.note = "The server could not be reached. The test alert was not sent.";
        box.noteKind = "warn";
        draw();
        return;
      }
      box.busy = false;
      if (result.status !== 202) {
        box.note =
          result.status === 429
            ? "Not sent. A project may send three test alerts an hour, and this one has used them."
            : "The test alert was refused: " +
              ((result.data && result.data.error) || "HTTP " + result.status) +
              ".";
        box.noteKind = "bad";
        draw();
        return;
      }
      box.alertId = (result.data && result.data.alertId) || "";
      remember({
        alertId: box.alertId,
        alertSender: box.status && box.status.senderCredential,
        alertRecipient: box.status && box.status.recipientKey,
        draft: {},
      });
      const bound = await call("/v1/operator/setup/test", {
        project: box.projectId,
        alertId: box.alertId,
      });
      if (bound.ok) {
        box.note =
          "The test alert was sent because you asked. Relay acceptance and push-trigger acceptance are below. Physical phone delivery is separate and was not observed.";
        box.noteKind = "";
      }
      await refreshDelivery();
      armPoll();
    }
    async function enableMonitoring(override) {
      if (box.busy) return;
      if (box.status && box.status.monitoring === "enabled") {
        location.assign("/dashboard");
        return;
      }
      if (override && !box.override) {
        box.note = "Check the warning before enabling monitoring without an accepted test.";
        box.noteKind = "warn";
        draw();
        return;
      }
      box.busy = true;
      const body = { id: box.status && box.status.monitorId };
      if (override) body.overrideAcknowledgement = "enable-without-accepted-test";
      const result = await call("/v1/operator/monitors/resume", body);
      box.busy = false;
      if (!result.ok) {
        if (!box.note) {
          box.note = (result.data && result.data.error) || "Monitoring stayed paused.";
          box.noteKind = "warn";
        }
        draw();
        return;
      }
      location.assign("/dashboard");
    }
    function acceptanceCopy(status) {
      if (!status) return "Readiness could not be summarized.";
      if (status.join === "invitation_cancelled") {
        return "The invitation was cancelled. Setup does not open another conversation. Ordinary alerts stay paused.";
      }
      if (status.join === "joined" && status.recipientTokenReady === true) {
        return "The recipient has joined and a push token is ready.";
      }
      if (status.join === "tokens_missing") {
        return "The recipient has joined, and no push token is ready. Ordinary alerts stay paused.";
      }
      if (status.join === "invited") {
        return "An invitation was sent. Ask the recipient to accept it in WhiteNoise. Ordinary alerts stay paused.";
      }
      if (status.conversationAuthority === "not_observed") {
        return "The conversation authority could not be read. This is not treated as joined or as not joined.";
      }
      return "The authority has not seen the recipient join. Ordinary alerts stay paused.";
    }
    function stepPanel() {
      const status = box.status;
      if (box.step === "project") {
        return [
          field("project", "Project id"),
          field("name", "Project name"),
          el("button", {
            type: "button",
            "data-action": "save-project",
            text: "Save project",
            onclick: saveProject,
          }),
        ];
      }
      if (box.step === "target") {
        return [
          field("monitor", "Monitor id"),
          field("monitorName", "Monitor name"),
          field("url", "HTTPS URL", "url"),
          el("button", {
            type: "button",
            "data-action": "save-target",
            text: "Save target",
            onclick: saveTarget,
          }),
        ];
      }
      if (box.step === "check") {
        return [
          field("interval", "Check interval in seconds", "number", { min: "60", max: "86400" }),
          field("failure", "Failures before an alert", "number", { min: "1", max: "10" }),
          field("recovery", "Successes before recovery", "number", { min: "1", max: "10" }),
          el("p", {
            class: "small muted",
            text: "The monitor stays paused. Saving these thresholds does not start ordinary alerts.",
          }),
          el("button", {
            type: "button",
            "data-action": "save-check",
            text: "Save check",
            onclick: saveCheck,
          }),
        ];
      }
      if (box.step === "sender") {
        return [
          el("p", {
            class: "small",
            text:
              status && status.sender
                ? "A dedicated sender is already saved. Generating again keeps that sender."
                : "Generate a dedicated sender here, or import one. Do not paste a personal Nostr private key.",
          }),
          el("button", {
            type: "button",
            "data-action": "generate-sender",
            text: "Generate a dedicated sender",
            onclick: generateSender,
          }),
          field("nsec", "Import a dedicated sender", "password"),
          el("button", {
            type: "button",
            "data-action": "import-sender",
            text: "Import dedicated sender",
            onclick: importSender,
          }),
        ];
      }
      if (box.step === "recipient") {
        return [
          field("recipient", "Recipient Nostr public key"),
          el(
            "fieldset",
            {},
            el("legend", { class: "small", text: "Conversation" }),
            el(
              "label",
              { class: "small" },
              el("input", {
                type: "radio",
                name: "conversation",
                value: "direct",
                checked: box.fields.conversation !== "group",
                onchange: () => {
                  box.fields.conversation = "direct";
                  draw();
                },
              }),
              " Direct conversation",
            ),
            el(
              "label",
              { class: "small" },
              el("input", {
                type: "radio",
                name: "conversation",
                value: "group",
                checked: box.fields.conversation === "group",
                onchange: () => {
                  box.fields.conversation = "group";
                  draw();
                },
              }),
              " Explicit group",
            ),
          ),
          box.fields.conversation === "group" ? field("groupName", "Group name") : null,
          el("button", {
            type: "button",
            "data-action": "save-recipient",
            text: "Save recipient",
            onclick: saveRecipient,
          }),
        ];
      }
      if (box.step === "conversation") {
        const cancelled = status && status.join === "invitation_cancelled";
        return [
          el("p", {
            text: cancelled
              ? "The invitation was cancelled. Setup does not open another conversation."
              : status && status.conversation === "group"
                ? "Establish the group on the authority. A group name saved only here is not a conversation."
                : "Establish the direct conversation on the authority.",
          }),
          cancelled
            ? null
            : el("button", {
                type: "button",
                "data-action": "establish",
                text: "Establish the conversation",
                onclick: establish,
              }),
        ];
      }
      if (box.step === "acceptance") {
        return [
          el("p", { text: acceptanceCopy(status) }),
          el("p", {
            class: "small",
            text: "Push readiness is shown separately from whether the recipient has joined.",
          }),
          el("p", {
            text:
              status && status.recipientTokenReady === true
                ? "A push token is ready."
                : "No push token is ready.",
          }),
        ];
      }
      if (box.step === "test") {
        const lines = deliveryLines();
        const established = status && status.conversationAuthority === "established";
        return [
          el("p", {
            text: "The test alert is sent only when you press the button. It does not enable monitoring.",
          }),
          el("button", {
            type: "button",
            "data-action": "send-test",
            text: "Send the test alert",
            disabled: established ? false : true,
            onclick: sendTest,
          }),
          el("p", { "data-delivery": "relay", text: "Relay acceptance: " + lines.relay + "." }),
          el("p", {
            "data-delivery": "push",
            text: "Push-trigger acceptance: " + lines.push + ".",
          }),
          el("p", {
            "data-delivery": "phone",
            text: "Physical phone delivery is separate and was not observed.",
          }),
        ];
      }
      const lines = deliveryLines();
      const accepted = lines.relay === "accepted" && lines.push === "accepted";
      return [
        el("p", {
          text: "Ordinary alerts stay paused until you enable monitoring. Relay acceptance and push-trigger acceptance are not phone delivery.",
        }),
        el("p", { text: "Relay acceptance: " + lines.relay + "." }),
        el("p", { text: "Push-trigger acceptance: " + lines.push + "." }),
        el("p", { text: "Physical phone delivery is separate and was not observed." }),
        el("button", {
          type: "button",
          "data-action": "enable",
          text:
            status && status.monitoring === "enabled"
              ? "Open the project dashboard"
              : "Enable monitoring",
          disabled: status && status.monitoring === "enabled" ? false : !accepted,
          onclick: () => enableMonitoring(false),
        }),
        el("p", {
          class: "notice warn",
          text: "Enabling monitoring without an accepted test can page the recipient before a relay and a push trigger have accepted a test alert. Physical phone delivery is still separate.",
        }),
        el(
          "label",
          { class: "small" },
          el("input", {
            type: "checkbox",
            "data-action": "override",
            checked: box.override,
            onchange: (event) => {
              box.override = event.target.checked;
              draw();
            },
          }),
          " I understand and want to enable monitoring without an accepted test",
        ),
        el("button", {
          type: "button",
          "data-action": "enable-override",
          text: "Enable without an accepted test",
          disabled: box.override ? false : true,
          onclick: () => enableMonitoring(true),
        }),
      ];
    }
    function draw() {
      const limit = box.status ? rank(furthest(box.status)) : 0;
      const children = [
        el("h1", { text: "Set up a project" }),
        el("p", {
          class: "small muted",
          text: "Direct conversation is the default. A group is used only when you ask for one, and only the authority can establish it. This page does not send a test alert until you press Send the test alert. It does not enable monitoring until you press Enable monitoring. Saving again keeps the same sender. Physical phone delivery is separate.",
        }),
      ];
      if (!box.token) {
        children.push(
          field("token", "Operator token", "password"),
          el("button", {
            type: "button",
            "data-action": "continue",
            text: "Continue",
            onclick: async () => {
              box.token = value("token");
              storeToken(box.token);
              state.token = box.token;
              await loadStatus(false);
              box.step = furthest(box.status);
              draw();
            },
          }),
        );
      } else {
        children.push(
          el(
            "ol",
            { class: "setup-steps" },
            SETUP_STEPS.map((item, index) =>
              el(
                "li",
                {},
                el("button", {
                  type: "button",
                  text: index + 1 + ". " + item[1],
                  "data-step": item[0],
                  "aria-current": box.step === item[0] ? "step" : false,
                  "aria-disabled": index > limit ? "true" : "false",
                  onclick: () => {
                    box.step = item[0];
                    box.focusStep = true;
                    draw();
                  },
                }),
              ),
            ),
          ),
          el("h2", { id: "setup-heading", tabindex: "-1", text: heading(box.step) }),
          ...stepPanel(),
        );
      }
      if (box.note) {
        children.push(
          el("p", {
            class: box.noteKind === "bad" ? "notice bad" : "notice warn",
            role: "status",
            "aria-live": "polite",
            text: box.note,
          }),
        );
      }
      if (box.status && box.status.summary) {
        children.push(
          el(
            "details",
            {},
            el("summary", { text: "Technical detail" }),
            el("p", { text: box.status.summary }),
          ),
        );
      }
      children.push(
        el("p", { class: "small" }, el("a", { href: "/dashboard", text: "Dashboard" })),
      );
      replace(
        app,
        el("section", { class: "card setup-card" }, el("div", { class: "body" }, children)),
      );
      if (box.focusStep) {
        const headingNode = document.getElementById("setup-heading");
        if (headingNode) headingNode.focus();
        box.focusStep = false;
      }
      const lines = deliveryLines();
      const waiting =
        box.step === "test" && (lines.relay === "waiting" || lines.push === "waiting");
      if (waiting) armPoll();
      else if (box.step !== "test") stopPoll();
    }
    function heading(step) {
      const found = SETUP_STEPS.find((item) => item[0] === step);
      return found ? found[1] : "Set up a project";
    }
    state.token = box.token;
    if (box.token) {
      loadStatus(false).then(() => {
        box.step = furthest(box.status);
        draw();
      }, draw);
    } else draw();
  }

  if (view === "public") startPublic();
  else if (view === "setup") startSetup();
  else startOperator();
})();
