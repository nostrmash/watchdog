(() => {
  "use strict";

  const logic = document.watchdogLogic;
  const { duration, ago, countPhrase } = logic;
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
    for (const child of children.flat(Infinity)) {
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
      else if (name !== "key" && name !== "value" && name !== "ref") node.removeAttribute(name);
    }
    for (const name of Object.keys(old)) {
      if (name.startsWith("on") && typeof old[name] === "function" && props[name] !== old[name]) {
        node.removeEventListener(name.slice(2), old[name]);
      }
    }
    for (const name of Object.keys(props)) {
      const value = props[name];
      if (name === "key" || name === "value") continue;
      if (name === "ref") {
        if (typeof value === "function") value(node);
        continue;
      }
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
    for (const child of children.flat(Infinity)) {
      if (child !== null && child !== undefined && child !== false) next.push(child);
    }
    patchChildren(parent, next);
  }

  function percent(ratio) {
    if (typeof ratio !== "number") return "\u2014";
    return (Math.floor(ratio * 10000 + 1e-6) / 100).toFixed(2) + "%";
  }

  /* Local time without seconds. The year appears only when it is not this year. */
  function clock(at) {
    if (typeof at !== "number") return "\u2014";
    const date = new Date(at);
    const options = { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" };
    options.hourCycle = "h23";
    if (date.getFullYear() !== new Date().getFullYear()) options.year = "numeric";
    return date.toLocaleString(undefined, options);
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

  function dayClass(ratio) {
    if (typeof ratio !== "number") return "";
    if (ratio >= 1) return "ok";
    return ratio >= 0.98 ? "warn" : "bad";
  }

  /* Lets a pointer or the arrow keys walk the `count` steps of a chart. The
     step under the cursor is described in the chart's readout line, so the
     chart needs no tab stop per data point. */
  function scrub(count, describe, rest) {
    const show = (svg, index) => {
      const box = svg.parentNode;
      const line = box && box.querySelector(".chart-readout");
      const at = Math.max(0, Math.min(count - 1, index));
      svg.__at = at;
      if (line) line.textContent = index < 0 ? rest : describe(at);
      const cursor = svg.querySelector(".chart-cursor");
      if (cursor) {
        const x = index < 0 ? -10 : svg.__x ? svg.__x(at) : at;
        cursor.setAttribute("x1", String(x));
        cursor.setAttribute("x2", String(x));
      }
    };
    return {
      tabindex: "0",
      onpointermove: (event) => {
        const svg = event.currentTarget;
        const bounds = svg.getBoundingClientRect();
        const ratio = (event.clientX - bounds.left) / Math.max(bounds.width, 1);
        show(svg, svg.__pick ? svg.__pick(ratio) : Math.floor(ratio * count));
      },
      onpointerleave: (event) => show(event.currentTarget, -1),
      onfocus: (event) => show(event.currentTarget, count - 1),
      onblur: (event) => show(event.currentTarget, -1),
      onkeydown: (event) => {
        const svg = event.currentTarget;
        const at = typeof svg.__at === "number" ? svg.__at : count - 1;
        const next =
          event.key === "ArrowLeft"
            ? at - 1
            : event.key === "ArrowRight"
              ? at + 1
              : event.key === "Home"
                ? 0
                : event.key === "End"
                  ? count - 1
                  : null;
        if (next === null) return;
        event.preventDefault();
        show(svg, next);
      },
    };
  }

  /* Ninety daily segments. A day with no stored checks is hatched. It is
     not drawn as uptime and not as an outage. `detail` adds the date axis
     and a readout that the pointer and the arrow keys drive. */
  function bars(firstDay, daily, detail) {
    const days = Array.isArray(daily) ? daily : [];
    const coverage = logic.uptimeCoverage(days);
    const slot = 2;
    const gap = 0.7;
    bars.seq = (bars.seq || 0) + 1;
    const patternId = "uptime-missing-" + String(bars.seq);
    const describe = (index) =>
      utcDate(firstDay + index * DAY) +
      " \u00b7 " +
      (typeof days[index] === "number" ? percent(days[index]) + " uptime" : "no data recorded");
    const rest =
      coverage.recorded === 0
        ? "No day in this window has recorded checks."
        : coverage.recorded +
          " of " +
          coverage.window +
          " days recorded \u00b7 " +
          countPhrase(coverage.failed, "day", "days") +
          " with failed checks";
    const label =
      "Daily uptime for the last " +
      coverage.window +
      " days. " +
      coverage.recorded +
      " days have data and " +
      coverage.failed +
      " of them had failed checks. Missing days are not uptime.";
    const svg = svgEl(
      "svg",
      {
        class: "bars",
        viewBox: "0 0 " + Math.max(days.length, 1) * slot + " 18",
        preserveAspectRatio: "none",
        role: "img",
        "aria-label": detail ? label + " Use the arrow keys to read each day." : label,
        ...(detail
          ? scrub(days.length, describe, rest)
          : {
              onpointermove: (event) => {
                const svg = event.currentTarget;
                const bounds = svg.getBoundingClientRect();
                const index = Math.floor(
                  ((event.clientX - bounds.left) / Math.max(bounds.width, 1)) * days.length,
                );
                const title = svg.querySelector("title");
                if (title && index >= 0 && index < days.length) {
                  title.textContent = describe(index);
                }
              },
            }),
      },
      svgEl("title", {}, label),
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
          svgEl("rect", { width: "0.45", height: "1.2", class: "hatch" }),
        ),
      ),
      days.map((ratio, index) => {
        const kind = dayClass(ratio) || "empty";
        const height = kind === "ok" ? 18 : kind === "warn" ? 12 : kind === "bad" ? 7 : 8;
        return svgEl("rect", {
          class: "bar " + kind,
          x: String(index * slot),
          y: String(18 - height),
          width: String(slot - gap),
          height: String(height),
          fill: kind === "empty" ? "url(#" + patternId + ")" : undefined,
        });
      }),
    );
    if (detail) {
      return el(
        "div",
        { class: "chart-box uptime-detail" },
        svg,
        el(
          "div",
          { class: "chart-axis" },
          el("span", { text: utcDate(firstDay) }),
          el("span", { text: utcDate(firstDay + Math.floor(days.length / 2) * DAY) }),
          el("span", { text: "Today" }),
        ),
        el("p", { class: "chart-readout", text: rest }),
      );
    }
    return el(
      "div",
      { class: "uptime-cell" },
      svg,
      coverage.partial || coverage.recorded === 0
        ? el("span", {
            class: "uptime-meta",
            text:
              coverage.recorded === 0
                ? "No history"
                : coverage.recorded + "/" + coverage.window + " d recorded",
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
            /* A column of controls has no heading, so its cell is not a header. */
            columns.map(([label, kind]) => el(label ? "th" : "td", { class: kind, text: label })),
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
    expand: "M12 3v10M9 5l2 3-2 3",
    chevron: "M6 3.5L10.5 8 6 12.5",
    down: "M3.5 6L8 10.5 12.5 6",
    check: "M3 8.5l3.2 3L13 4.5",
    alert: "M8 2.5l6 10.5H2L8 2.5zM8 6.5v3M8 11.2v.1",
    info: "M8 14A6 6 0 108 2a6 6 0 000 12zM8 7.2v3.6M8 5v.1",
    pause: "M5.5 3.5v9M10.5 3.5v9",
  };

  function icon(name, kind) {
    return svgEl(
      "svg",
      {
        class: kind || "nav-icon",
        viewBox: "0 0 16 16",
        "aria-hidden": "true",
        focusable: "false",
      },
      svgEl("path", {
        d: ICON[name] || ICON.overview,
        fill: "none",
        stroke: "currentColor",
        "stroke-width": "1.4",
        "stroke-linecap": "round",
        "stroke-linejoin": "round",
      }),
    );
  }

  applyTheme(storedTheme());

  /* The page emits three scripts and loads nothing from another origin, so
     any violation comes from something added on the way to the browser or
     inside it. Each one is recorded as a directive and a category. The
     blocked address, its query and any script text are never kept. */
  function cspSource(event) {
    const blocked = String(event.blockedURI || "");
    if (blocked === "inline") {
      for (const script of document.scripts) {
        if (!script.src && script.textContent.indexOf("/cdn-cgi/") !== -1) return "edge";
      }
      return document.scripts.length > 3 ? "injected" : "inline";
    }
    if (blocked === "eval" || blocked === "data") return blocked;
    if (/^[a-z-]+-extension:?/.test(blocked)) return "extension";
    if (blocked.indexOf(location.origin + "/cdn-cgi/") === 0) return "edge";
    if (blocked.indexOf(location.origin + "/") === 0) return "same-origin";
    return blocked ? "other-origin" : "unknown";
  }

  const cspViolations = [];
  document.addEventListener("securitypolicyviolation", (event) => {
    const blocked = String(event.blockedURI || "");
    const entry = {
      directive: event.violatedDirective || event.effectiveDirective || "unknown",
      blocked:
        blocked === "inline" || blocked === "eval" || blocked === "data" ? blocked : "blocked",
      source: cspSource(event),
      count: 1,
    };
    const same = cspViolations.find(
      (item) => item.directive === entry.directive && item.source === entry.source,
    );
    if (same) same.count += 1;
    else cspViolations.push(entry);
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
    latency: latency,
    checkTypes: checkTypes,
    kindLabel: kindLabel,
    typePicker: typePicker,
    explain: explain,
    explainNode: explainNode,
    svgEl: svgEl,
    scrub: scrub,
    utcTime: utcTime,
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
