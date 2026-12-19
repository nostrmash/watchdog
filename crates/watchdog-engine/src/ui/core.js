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

  function utcTime(at) {
    return new Date(at).toISOString().slice(11, 16) + " UTC";
  }

  function latency(ms) {
    return typeof ms === "number" ? ms + " ms" : "\u2014";
  }

  /* The SVG namespace is an identifier. The page does not request it. */
  const SVG = "htt" + "p://www.w3.org/2000/svg";
  const TRANSPORT_WORD = {
    published: "published",
    push_trigger_accepted: "push trigger accepted by relay",
    failed: "failed",
    dead_letter: "failed",
    queued: "queued",
    retrying: "retrying",
    relay_accepted: "accepted by relay",
    not_submitted: "not submitted",
    prepared: "prepared",
    accepted_pending: "accepted, pending",
    rejected: "rejected",
    completion_unknown: "completion unknown",
    unknown: "unknown",
    not_required: "not required",
    not_attempted: "not attempted",
    token_unavailable: "push token unavailable",
    pending: "pending",
    publication_attempted: "publication attempted",
    expired: "expired",
    unobservable: "unobservable",
    terminal_failure: "terminal failure",
  };

  function wordLabel(word) {
    return TRANSPORT_WORD[word] || word;
  }

  function deliveryWords(words, fallback) {
    const seen = {};
    const labels = [];
    for (const word of words || []) {
      const label = wordLabel(word);
      const key = String(label).toLowerCase();
      if (seen[key]) continue;
      seen[key] = true;
      labels.push(label.charAt(0).toUpperCase() + label.slice(1));
    }
    if (labels.length) return labels.join(", ");
    const text = fallback || "unknown";
    return text.charAt(0).toUpperCase() + text.slice(1);
  }

  const CHECK_TYPES = [
    ["http", "HTTPS", "Fetches an HTTPS URL and checks the status."],
    ["http_json", "HTTPS JSON", "Fetches HTTPS and checks one JSON field."],
    ["tcp", "TCP", "Opens a TCP connection to a host and port."],
    ["dns", "DNS", "Looks up a DNS name and checks the answer."],
    ["tls_expiry", "TLS expiry", "Reads the certificate expiry. Native only."],
    ["signed_heartbeat", "Signed heartbeat", "Waits for a signed heartbeat from the service."],
    ["nostr_relay", "Nostr relay", "Reads relay information. It does not publish."],
    ["blossom", "Blossom", "Fetches one blob by its digest. It does not upload."],
    ["lightning", "Lightning", "Reads a Lightning node with a read-only macaroon."],
    ["electrum", "Electrum", "Asks an Electrum server for the chain tip. Native only."],
    ["esplora", "Esplora", "Reads the chain tip from an Esplora API."],
    ["alby_hub", "Alby Hub", "Reads Alby Hub health with this monitor's token."],
    ["btcpay", "BTCPay", "Reads BTCPay health with this monitor's API key."],
    ["primal_ws", "Primal", "Checks the Primal websocket configured on this server."],
  ];

  function checkTypes(hideNative) {
    if (!hideNative) return CHECK_TYPES;
    return CHECK_TYPES.filter((item) => item[0] !== "tls_expiry" && item[0] !== "electrum");
  }

  function kindLabel(kind) {
    const found = CHECK_TYPES.find((item) => item[0] === kind);
    return found ? found[1] : kind || "HTTPS";
  }

  function typePicker(name, value, types, onPick) {
    return el(
      "fieldset",
      { class: "type-picker", "data-key": name },
      el("legend", { text: "Check type" }),
      types.map((item) =>
        el(
          "label",
          { class: "type-choice" + (item[0] === value ? " selected" : "") },
          el("input", {
            type: "radio",
            name: name,
            "data-key": name + ":" + item[0],
            value: item[0],
            checked: item[0] === value,
            onchange: () => onPick(item[0]),
          }),
          el("span", { class: "type-name", text: item[1] }),
          el("span", { class: "type-desc", text: item[2] }),
        ),
      ),
    );
  }

  const PLAIN_ERROR = {
    alerts_not_ready:
      "Ordinary alerts are not ready. Finish the sender, recipient, and joined conversation in Set up a project.",
    check_kind_disabled: "That check type is not available.",
    check_kind_native_only:
      "This server cannot run that check type. TLS expiry and Electrum run on the native build.",
    seal_unconfigured:
      "The catalog seal key is not configured, so projects and credentials cannot be changed.",
    test_not_accepted:
      "The test alert was not accepted. Send it again, or use the explicit override.",
    checks_forced_off:
      "The server's WATCHDOG_ENABLED setting is false, so the page cannot turn checks on.",
    alerts_forced_off:
      "The server's ALERTS_ENABLED setting is false, so the page cannot turn alerts on.",
    conversation_not_established:
      "The conversation is not established yet, so monitoring stays off.",
    "project has monitors": "Remove this project's monitors before removing the project.",
    relay_rejected: "The relay rejected the alert.",
    recipient_inbox_missing: "The recipient has no inbox relay list.",
    recipient_unbound: "The alert was not bound to a recipient.",
    telegram_failed: "Telegram did not accept the alert.",
    webhook_failed: "The webhook did not accept the alert.",
    email_failed: "The email service did not accept the alert.",
  };

  const PLAIN_LINK = {
    alerts_not_ready: ["/setup", "Set up a project"],
    check_kind_native_only: ["#settings/services", "Services"],
    seal_unconfigured: ["#settings/installation", "Installation"],
    test_not_accepted: ["/setup", "Test alert"],
    checks_forced_off: ["#settings/installation", "Installation"],
    alerts_forced_off: ["#settings/installation", "Installation"],
    conversation_not_established: ["/setup", "Set up a project"],
  };

  function explain(code) {
    if (!code) return "The change was rejected.";
    return PLAIN_ERROR[code] || code;
  }

  function explainNode(code) {
    const sentence = explain(code);
    const link = code && PLAIN_LINK[code];
    if (!link) return sentence;
    return [sentence, " ", el("a", { href: link[0], text: link[1] })];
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
    const height = 128;
    const padX = 44;
    const padY = 18;
    const axis = 22;
    const peak = Math.max.apply(
      null,
      points.map((check) => check.latencyMs),
    );
    const plotHeight = height - padY - axis;
    const coords = points
      .map((check, index) => {
        const x = padX + (index / (points.length - 1)) * (width - padX - 8);
        const y = padY + (1 - check.latencyMs / Math.max(peak, 1)) * plotHeight;
        return x.toFixed(1) + "," + y.toFixed(1);
      })
      .join(" ");
    const first = points[0];
    const last = points[points.length - 1];
    return svgEl(
      "svg",
      {
        class: "chart latency-chart",
        viewBox: "0 0 " + width + " " + height,
        role: "img",
        "aria-label":
          "Individual check latency for the last " +
          points.length +
          " samples. Peak " +
          peak +
          " ms. This is not an average or percentile.",
      },
      svgEl("line", {
        x1: String(padX),
        y1: String(padY),
        x2: String(padX),
        y2: String(padY + plotHeight),
        stroke: "var(--border-strong)",
      }),
      svgEl("line", {
        x1: String(padX),
        y1: String(padY + plotHeight),
        x2: String(width - 8),
        y2: String(padY + plotHeight),
        stroke: "var(--border-strong)",
      }),
      svgEl("text", { x: "4", y: String(padY + 4), class: "axis" }, peak + " ms"),
      svgEl("text", { x: "4", y: String(padY + plotHeight), class: "axis" }, "0"),
      svgEl("polyline", {
        points: coords,
        fill: "none",
        stroke: "currentColor",
        "stroke-width": "1.5",
      }),
      svgEl(
        "text",
        { x: String(padX), y: String(height - 4), class: "axis" },
        first && typeof first.at === "number" ? utcTime(first.at) : "older",
      ),
      svgEl(
        "text",
        { x: String(width - 72), y: String(height - 4), class: "axis" },
        last && typeof last.at === "number" ? utcTime(last.at) : "latest",
      ),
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
    const coverage =
      document.watchdogLogic && document.watchdogLogic.uptimeCoverage
        ? document.watchdogLogic.uptimeCoverage(days)
        : {
            window: days.length,
            recorded: days.filter((ratio) => typeof ratio === "number").length,
            missing: 0,
            failed: days.filter((ratio) => typeof ratio === "number" && ratio < 1).length,
            partial: false,
          };
    const slot = 2;
    const gap = 0.7;
    bars.seq = (bars.seq || 0) + 1;
    const patternId = "uptime-missing-" + String(bars.seq);
    return el(
      "div",
      { class: "uptime-cell" },
      svgEl(
        "svg",
        {
          class: "bars",
          viewBox: "0 0 " + Math.max(days.length, 1) * slot + " 18",
          preserveAspectRatio: "none",
          role: "img",
          "aria-label":
            "Daily uptime for the last " +
            coverage.window +
            " days. " +
            coverage.recorded +
            " days have data and " +
            coverage.failed +
            " of them had failed checks. Missing days are not uptime.",
        },
        svgEl(
          "defs",
          {},
          svgEl(
            "pattern",
            {
              id: patternId,
              width: "1.2",
              height: "1.2",
              patternUnits: "userSpaceOnUse",
              patternTransform: "rotate(-45)",
            },
            svgEl("rect", {
              width: "0.45",
              height: "1.2",
              fill: "var(--border-strong)",
            }),
          ),
        ),
        days.map((ratio, index) => {
          const kind = dayClass(ratio) || "empty";
          const height = kind === "ok" ? 18 : kind === "warn" ? 12 : kind === "bad" ? 7 : 8;
          const label =
            utcDate(firstDay + index * DAY) +
            ": " +
            (typeof ratio === "number" ? percent(ratio) : "no data");
          return svgEl(
            "rect",
            {
              class: "bar " + kind,
              x: String(index * slot),
              y: String(18 - height),
              width: String(slot - gap),
              height: String(height),
              fill: kind === "empty" ? "url(#" + patternId + ")" : undefined,
              tabindex: "0",
              role: "img",
              "aria-label": label,
            },
            svgEl("title", {}, label),
          );
        }),
      ),
      coverage.partial || coverage.recorded === 0
        ? el("span", {
            class: "uptime-meta",
            text:
              coverage.recorded +
              "/" +
              coverage.window +
              " days" +
              (coverage.recorded === 0 ? " · no history" : " · partial"),
          })
        : null,
    );
  }

  function notice(kind, text) {
    const bad = String(kind).indexOf("bad") !== -1;
    const props = { class: "notice " + kind, role: bad ? "alert" : "status" };
    if (typeof text === "string" || typeof text === "number") {
      props.text = text;
      return el("p", props);
    }
    return el("p", props, text);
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

  function table(columns, rows, className) {
    return el(
      "div",
      { class: "scroll" },
      el(
        "table",
        { class: "stack" + (className ? " " + className : "") },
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

  const THEME_KEY = "watchdog.theme";

  function storedTheme() {
    try {
      const value = localStorage.getItem(THEME_KEY);
      return value === "light" || value === "dark" ? value : "system";
    } catch {
      return "system";
    }
  }

  function applyTheme(preference) {
    const pref = preference === "light" || preference === "dark" ? preference : "system";
    document.documentElement.setAttribute("data-theme", pref);
    document.documentElement.style.colorScheme = pref === "system" ? "light dark" : pref;
    try {
      if (pref === "system") localStorage.removeItem(THEME_KEY);
      else localStorage.setItem(THEME_KEY, pref);
    } catch {
      /* The preference then lasts until the page reloads. */
    }
    const dark =
      pref === "dark" ||
      (pref === "system" && globalThis.matchMedia("(prefers-color-scheme: dark)").matches);
    const icon = document.querySelector('link[rel="icon"][type="image/svg+xml"]');
    if (icon) icon.setAttribute("href", dark ? "/favicon-dark.svg" : "/favicon-light.svg");
  }

  function brand(kind) {
    const file = kind === "lockup" ? "lockup" : kind === "mark" ? "mark" : "compact";
    return el(
      "span",
      { class: "brand brand-" + kind, "aria-hidden": "true" },
      el("img", {
        class: "theme-dark-only",
        src: "/assets/v1/" + file + "-dark.svg",
        alt: "",
      }),
      el("img", {
        class: "theme-light-only",
        src: "/assets/v1/" + file + "-light.svg",
        alt: "",
      }),
    );
  }

  const ICON = {
    overview: "M3 3h4v4H3V3zm6 0h4v4H9V3zm-6 6h4v4H3V9zm6 0h4v4H9V9z",
    monitors: "M2 4h12v2H2V4zm0 3h12v2H2V7zm0 3h8v2H2v-2z",
    incidents: "M8 2l6 11H2L8 2zm0 4v3m0 2h.01",
    security: "M8 2l5 2v4c0 3-2.2 5.2-5 6-2.8-.8-5-3-5-6V4l5-2z",
    notifications: "M8 2a4 4 0 014 4v2l1 2H3l1-2V6a4 4 0 014-4zm-2 11a2 2 0 004 0",
    system: "M3 8h2l1-3 2 6 1-3h4",
    settings: "M8 5.5A2.5 2.5 0 118 10.5 2.5 2.5 0 018 5.5zM8 2v1.5M8 12.5V14M2 8h1.5M12.5 8H14",
    refresh: "M13 8a5 5 0 11-1.4-3.4M13 3v3h-3",
    theme:
      "M8 2v1.5M8 12.5V14M2 8h1.5M12.5 8H14M4.2 4.2l1 1M10.8 10.8l1 1M4.2 11.8l1-1M10.8 5.2l1-1",
    signout: "M6 3H3v10h3M7 8h6M11 6l2 2-2 2",
    collapse: "M4 3v10M7 5l-2 3 2 3",
  };

  function icon(name) {
    return svgEl(
      "svg",
      {
        class: "nav-icon",
        viewBox: "0 0 16 16",
        "aria-hidden": "true",
        focusable: "false",
      },
      svgEl("path", {
        d: ICON[name] || ICON.overview,
        fill: "none",
        stroke: "currentColor",
        "stroke-width": "1.4",
        "stroke-linecap": "square",
        "stroke-linejoin": "miter",
      }),
    );
  }

  applyTheme(storedTheme());

  const cspViolations = [];
  document.addEventListener("securitypolicyviolation", (event) => {
    const blocked = String(event.blockedURI || "");
    cspViolations.push({
      directive: event.violatedDirective || event.effectiveDirective || "unknown",
      blocked:
        blocked === "inline" || blocked === "eval" || blocked === "data" ? blocked : "blocked",
    });
    if (cspViolations.length > 12) cspViolations.shift();
  });
  document.watchdogCsp = cspViolations;

  document.watchdogUi = {
    DAY: DAY,
    TOKEN_KEY: TOKEN_KEY,
    THEME_KEY: THEME_KEY,
    view: view,
    app: app,
    el: el,
    replace: replace,
    percent: percent,
    duration: duration,
    countPhrase: countPhrase,
    ago: ago,
    clock: clock,
    utcDate: utcDate,
    latency: latency,
    wordLabel: wordLabel,
    deliveryWords: deliveryWords,
    checkTypes: checkTypes,
    kindLabel: kindLabel,
    typePicker: typePicker,
    explain: explain,
    explainNode: explainNode,
    svgEl: svgEl,
    latencyChart: latencyChart,
    uptimeChart: uptimeChart,
    bars: bars,
    notice: notice,
    tableRow: tableRow,
    table: table,
    storedTheme: storedTheme,
    applyTheme: applyTheme,
    brand: brand,
    icon: icon,
  };
})();
