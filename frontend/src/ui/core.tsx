import type { KeyboardEvent, PointerEvent, ReactNode } from "react";
import { duration, ago, countPhrase, uptimeCoverage } from "../model/logic";
const logic = { uptimeCoverage };
const DAY = 86400000;
const TOKEN_KEY = "watchdog.token";
const THEME_KEY = "watchdog.theme";

type ChartSvg = SVGSVGElement & {
  __at?: number;
  __pick?: (ratio: number) => number;
  __x?: (at: number) => number;
};

function percent(ratio: unknown) {
  if (typeof ratio !== "number") return "\u2014";
  return (Math.floor(ratio * 10000 + 1e-6) / 100).toFixed(2) + "%";
}

/* Local time without seconds. The year appears only when it is not this year. */
function clock(at: unknown) {
  if (typeof at !== "number") return "\u2014";
  const date = new Date(at);
  const options: Intl.DateTimeFormatOptions = {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  };
  if (date.getFullYear() !== new Date().getFullYear()) options.year = "numeric";
  return date.toLocaleString(undefined, options);
}

function utcDate(at: number) {
  return new Date(at).toISOString().slice(0, 10);
}

function utcTime(at: number) {
  return new Date(at).toISOString().slice(11, 16) + " UTC";
}

function latency(ms: unknown) {
  return typeof ms === "number" ? ms + " ms" : "\u2014";
}

const CHECK_TYPES: Array<[string, string, string]> = [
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

function checkTypes(hideNative?: boolean) {
  if (!hideNative) return CHECK_TYPES;
  return CHECK_TYPES.filter((item) => item[0] !== "tls_expiry" && item[0] !== "electrum");
}

function kindLabel(kind?: string) {
  const found = CHECK_TYPES.find((item) => item[0] === kind);
  return found ? found[1] : kind || "HTTPS";
}

function typePicker(
  name: string,
  value: string,
  types: Array<[string, string, string]>,
  onPick: (kind: string) => void,
) {
  return (
    <fieldset key={name} className="type-picker" data-key={name}>
      <legend>Check type</legend>
      {types.map((item) => (
        <label className={"type-choice" + (item[0] === value ? " selected" : "")}>
          <input
            key={name + ":" + item[0]}
            type="radio"
            name={name}
            data-key={name + ":" + item[0]}
            value={item[0]}
            checked={item[0] === value}
            onChange={() => onPick(item[0])}
          />
          <span className="type-name">{item[1]}</span>
          <span className="type-desc">{item[2]}</span>
        </label>
      ))}
    </fieldset>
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
  conversation_not_established: "The conversation is not established yet, so monitoring stays off.",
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

function explain(code?: unknown) {
  if (typeof code !== "string" || !code) return "The change was rejected.";
  return PLAIN_ERROR[code as keyof typeof PLAIN_ERROR] || code;
}

function explainNode(code?: unknown) {
  const sentence = explain(code);
  const link = typeof code === "string" ? PLAIN_LINK[code as keyof typeof PLAIN_LINK] : undefined;
  if (!link) return sentence;
  return [sentence, " ", <a href={link[0]}>{link[1]}</a>];
}

function dayClass(ratio: unknown) {
  if (typeof ratio !== "number") return "";
  if (ratio >= 1) return "ok";
  return ratio >= 0.98 ? "warn" : "bad";
}

/* Lets a pointer or the arrow keys walk the `count` steps of a chart. The
     step under the cursor is described in the chart's readout line, so the
     chart needs no tab stop per data point. */
function scrub(count: number, describe: (index: number) => string, rest: string) {
  const show = (svg: ChartSvg, index: number) => {
    const box = svg.parentNode;
    const line = box instanceof Element ? box.querySelector(".chart-readout") : null;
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
    tabIndex: 0,
    onPointerMove: (event: PointerEvent<SVGSVGElement>) => {
      const svg = event.currentTarget as ChartSvg;
      const bounds = svg.getBoundingClientRect();
      const ratio = (event.clientX - bounds.left) / Math.max(bounds.width, 1);
      show(svg, svg.__pick ? svg.__pick(ratio) : Math.floor(ratio * count));
    },
    onPointerLeave: (event: PointerEvent<SVGSVGElement>) =>
      show(event.currentTarget as ChartSvg, -1),
    onFocus: (event: { currentTarget: SVGSVGElement }) =>
      show(event.currentTarget as ChartSvg, count - 1),
    onBlur: (event: { currentTarget: SVGSVGElement }) => show(event.currentTarget as ChartSvg, -1),
    onKeyDown: (event: KeyboardEvent<SVGSVGElement>) => {
      const svg = event.currentTarget as ChartSvg;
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
function bars(firstDay: number, daily: unknown, detail?: boolean) {
  const days = Array.isArray(daily) ? daily : [];
  const coverage = logic.uptimeCoverage(days);
  const slot = 2;
  const gap = 0.7;
  barsSeq += 1;
  const patternId = "uptime-missing-" + String(barsSeq);
  const describe = (index: number) =>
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
  const svg = (
    <svg
      className="bars"
      viewBox={"0 0 " + Math.max(days.length, 1) * slot + " 18"}
      preserveAspectRatio="none"
      role="img"
      aria-label={detail ? label + " Use the arrow keys to read each day." : label}
      {...(detail
        ? scrub(days.length, describe, rest)
        : {
            onPointerMove: (event) => {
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
          })}
    >
      <title>{label}</title>
      <defs>
        <pattern
          id={patternId}
          width="1.2"
          height="1.2"
          patternUnits="userSpaceOnUse"
          patternTransform="rotate(-45)"
        >
          <rect width="0.45" height="1.2" className="hatch" />
        </pattern>
      </defs>
      {days.map((ratio, index) => {
        const kind = dayClass(ratio) || "empty";
        const height = kind === "ok" ? 18 : kind === "warn" ? 12 : kind === "bad" ? 7 : 8;
        return (
          <rect
            className={"bar " + kind}
            x={String(index * slot)}
            y={String(18 - height)}
            width={String(slot - gap)}
            height={String(height)}
            fill={kind === "empty" ? "url(#" + patternId + ")" : undefined}
          />
        );
      })}
    </svg>
  );
  if (detail) {
    return (
      <div className="chart-box uptime-detail">
        {svg}
        <div className="chart-axis">
          <span>{utcDate(firstDay)}</span>
          <span>{utcDate(firstDay + Math.floor(days.length / 2) * DAY)}</span>
          <span>Today</span>
        </div>
        <p className="chart-readout">{rest}</p>
      </div>
    );
  }
  return (
    <div className="uptime-cell">
      {svg}
      {coverage.partial || coverage.recorded === 0 ? (
        <span className="uptime-meta">
          {coverage.recorded === 0
            ? "No history"
            : coverage.recorded + "/" + coverage.window + " d recorded"}
        </span>
      ) : null}
    </div>
  );
}

let barsSeq = 0;

function notice(kind: string, text: ReactNode) {
  const bad = String(kind).indexOf("bad") !== -1;
  const role = bad ? "alert" : "status";
  if (typeof text === "string" || typeof text === "number") {
    return (
      <p className={"notice " + kind} role={role}>
        {text}
      </p>
    );
  }
  return (
    <p className={"notice " + kind} role={role}>
      {text}
    </p>
  );
}

/* A table whose cells carry the name of their column, so that a narrow
     screen can show each row as a labelled list. `columns` holds
     [label, class] pairs and a cell is text, a node or a list of nodes. */
function tableCells(columns: ReadonlyArray<readonly string[]>, cells: ReactNode[]) {
  return cells.map((content, index) => {
    const column = columns[index] || ["", ""];
    const label = column[0] || "";
    const kind = column[1] || "";
    return typeof content === "string" ? (
      <td className={kind} data-label={label || undefined}>
        {content}
      </td>
    ) : (
      <td className={kind} data-label={label || undefined}>
        {content}
      </td>
    );
  });
}

function tableRow(columns: ReadonlyArray<readonly string[]>, cells: ReactNode[]) {
  return <tr>{tableCells(columns, cells)}</tr>;
}

function table(columns: ReadonlyArray<readonly string[]>, rows: ReactNode, className?: string) {
  return (
    <div className="scroll">
      <table className={"stack" + (className ? " " + className : "")}>
        <thead>
          <tr>
            {columns.map(([label, kind]) =>
              label ? <th className={kind}>{label}</th> : <td className={kind}>{label}</td>,
            )}
          </tr>
        </thead>
        <tbody>{rows}</tbody>
      </table>
    </div>
  );
}

function fieldValue(event: { currentTarget: EventTarget | null }): string {
  const target = event.currentTarget;
  if (
    target instanceof HTMLInputElement ||
    target instanceof HTMLSelectElement ||
    target instanceof HTMLTextAreaElement
  ) {
    return target.value;
  }
  return "";
}

function storedTheme() {
  try {
    const value = localStorage.getItem(THEME_KEY);
    return value === "light" || value === "dark" ? value : "system";
  } catch {
    return "system";
  }
}

function applyTheme(preference: string) {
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

function brand(kind: string) {
  const file = kind === "lockup" ? "lockup" : kind === "mark" ? "mark" : "compact";
  return (
    <span className={"brand brand-" + kind} aria-hidden="true">
      <img className="theme-dark-only" src={"/assets/v1/" + file + "-dark.svg"} alt="" />
      <img className="theme-light-only" src={"/assets/v1/" + file + "-light.svg"} alt="" />
    </span>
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
  theme: "M8 2v1.5M8 12.5V14M2 8h1.5M12.5 8H14M4.2 4.2l1 1M10.8 10.8l1 1M4.2 11.8l1-1M10.8 5.2l1-1",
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

function icon(name: string, kind?: string) {
  return (
    <svg className={kind || "nav-icon"} viewBox="0 0 16 16" aria-hidden="true" focusable="false">
      <path
        d={ICON[name as keyof typeof ICON] || ICON.overview}
        fill="none"
        stroke="currentColor"
        strokeWidth="1.4"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

export {
  DAY,
  TOKEN_KEY,
  THEME_KEY,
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
  scrub,
  utcTime,
  bars,
  notice,
  tableCells,
  tableRow,
  table,
  fieldValue,
  storedTheme,
  applyTheme,
  brand,
  icon,
};
