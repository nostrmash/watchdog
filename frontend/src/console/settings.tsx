import type { AlertRoute, ManageState, Monitor, Project } from "./types";
import {
  fetchCatalog,
  fetchCredentials,
  fetchInstallation,
  fetchOnboarding,
  fetchRevisions,
  OperatorReadError,
} from "../query/fetchers";
import { queryClient } from "../query/client";
import * as L from "../model/model";
import {
  duration,
  countPhrase,
  clock,
  checkTypes,
  kindLabel,
  typePicker,
  explain,
  explainNode,
  notice,
  tableCells,
  tableRow,
  table,
  fieldValue,
} from "../ui/core";
import { card, ev, fact, pill, sealMissing, stamp, status } from "./pieces";
import { api, askConfirm, mark, projectName, refresh, render, sendTest, state } from "./store";

/* ---------------------------------------------------------------- */
/* Settings: reads and writes                                        */
/* ---------------------------------------------------------------- */

export function alertProjects() {
  const layer =
    state.manage.layer && Array.isArray(state.manage.layer.projects)
      ? state.manage.layer.projects
      : [];
  const seen: Record<string, boolean> = {};
  const projects: Project[] = [];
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
export async function loadManage() {
  try {
    const [catalog, revisions, credentials] = await Promise.all([
      queryClient.fetchQuery({
        queryKey: ["operator", "catalog", state.token ? "current" : "none"],
        queryFn: ({ signal }) => fetchCatalog(state.token, signal),
        staleTime: 0,
      }),
      queryClient.fetchQuery({
        queryKey: ["operator", "revisions", state.token ? "current" : "none"],
        queryFn: ({ signal }) => fetchRevisions(state.token, signal),
        staleTime: 0,
      }),
      queryClient.fetchQuery({
        queryKey: ["operator", "credentials", state.token ? "current" : "none"],
        queryFn: ({ signal }) => fetchCredentials(state.token, signal),
        staleTime: 0,
      }),
    ]);
    /* A server that has not saved a catalog yet answers with no revision.
         That is a read that succeeded. */
    let layer: ManageState["layer"] = null;
    let documentOk = true;
    if (typeof catalog.document === "string" && catalog.document) {
      try {
        layer = JSON.parse(catalog.document) as ManageState["layer"];
      } catch {
        documentOk = false;
      }
    }
    if (!documentOk) {
      mark("catalog", false);
      state.manage.error = "invalid_response";
    } else {
      mark("catalog", true);
      state.manage.dirty = false;
      state.manage.revision = typeof catalog.revision === "number" ? catalog.revision : null;
      state.manage.error = "";
      state.manage.layer = layer;
    }
    state.manage.revisions = revisions.revisions;
    state.manage.credentialsKnown = true;
    state.manage.credentials = credentials.credentials;
  } catch (error) {
    mark("catalog", false);
    state.manage.credentialsKnown = false;
    state.manage.error = error instanceof OperatorReadError ? error.code : "catalog_unavailable";
  }
}

/* One onboarding read per project, four at a time. Each project keeps its
     own evidence, so one slow or failed project does not decide the others. */
export async function loadAlertReadiness() {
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
      if (!project) break;
      const slot = state.readiness[project.id] || { evidence: L.emptyEvidence(), data: null };
      let onboarding = null;
      try {
        onboarding = await queryClient.fetchQuery({
          queryKey: ["operator", "onboarding", project.id],
          queryFn: ({ signal }) => fetchOnboarding(state.token, project.id, signal),
          staleTime: 0,
        });
      } catch {
        onboarding = null;
      }
      const ok = Boolean(onboarding);
      state.readiness[project.id] = {
        evidence: L.applyEvidence(slot.evidence, { ok }, Date.now()),
        data: ok ? onboarding : slot.data,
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

export async function loadInstallation() {
  if (!state.token || !state.operator || state.installationLoading) return;
  state.installationLoading = true;
  try {
    state.installation = await queryClient.fetchQuery({
      queryKey: ["operator", "installation"],
      queryFn: ({ signal }) => fetchInstallation(state.token, signal),
      staleTime: 0,
    });
    mark("installation", true);
    state.installationError = "";
  } catch (error) {
    mark("installation", false);
    state.installationError = error instanceof OperatorReadError ? error.code : "unavailable";
  }
  state.installationLoading = false;
  render();
}

export async function operatorWrite(path: string, body?: Record<string, unknown>) {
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

export async function manageChange(
  path: string,
  body: Record<string, unknown> | undefined,
  done: string,
  after?: (data: Record<string, unknown>) => void,
) {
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
      state.manage.note =
        typeof result.data.error === "string" ? result.data.error : "The change was rejected.";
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

export function rosterKeys() {
  return (state.manage.draft.roster || "")
    .split(/\s+/)
    .map((item) => item.trim())
    .filter(Boolean);
}

export function rosterNote(action: string, data: Record<string, unknown>) {
  const phase = typeof data.phase === "string" ? data.phase : "";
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
  return typeof data.error === "string" && data.error
    ? data.error
    : "The roster transition was refused.";
}

export async function changeRoster(action: string) {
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
        if (typeof data.phase === "string") state.manage.rosterPhase = data.phase;
        if (typeof target === "string" && target) state.manage.rosterTarget = target;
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

export function projectIds() {
  const seen: Record<string, boolean> = {};
  const ids: string[] = [];
  const add = (id: string) => {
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

export function manageProblem(key: string, raw: string) {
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

export function manageNote() {
  if (!state.manage.note) return null;
  return notice(state.manage.noteKind || "warn", explainNode(state.manage.note));
}

export async function showHistory(id: string) {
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

export function monitorPaused(id: string) {
  const layer = state.manage.layer || {};
  const paused = Array.isArray(layer.paused) ? layer.paused : [];
  if (paused.indexOf(id) !== -1) return true;
  const overview = (state.overview && state.overview.monitors) || [];
  const live = overview.find((monitor) => monitor.id === id);
  return live ? live.enabled === false : false;
}

export function monitorDraftBody() {
  const draft = state.manage.draft;
  const number = (key: string, fallback: number) => {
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

export function manageField(
  key: string,
  label: string,
  options?: {
    wide?: boolean;
    type?: string;
    numeric?: boolean;
    disabled?: boolean;
    hint?: string;
  },
) {
  const more = options || {};
  const problem = state.manage.fieldErrors[key] || "";
  const id = "manage-" + key;
  return (
    <label className={"field" + (more.wide ? " wide-field" : "")} htmlFor={id}>
      {label}
      <input
        key={"manage:" + key}
        id={id}
        data-key={"manage:" + key}
        type={more.type || "text"}
        autoComplete={more.type === "password" ? "new-password" : "off"}
        spellCheck="false"
        inputMode={more.numeric ? "numeric" : undefined}
        disabled={more.disabled || undefined}
        value={state.manage.draft[key] || ""}
        aria-invalid={problem ? "true" : undefined}
        aria-describedby={problem ? id + "-error" : more.hint ? id + "-hint" : undefined}
        onInput={(event) => {
          state.manage.draft[key] = fieldValue(event);
          const previous = state.manage.fieldErrors[key] || "";
          const next = manageProblem(key, fieldValue(event));
          if (next) state.manage.fieldErrors[key] = next;
          else delete state.manage.fieldErrors[key];
          if (next !== previous) render();
        }}
      />
      {problem ? (
        <span id={id + "-error"} className="field-error" role="alert">
          {problem}
        </span>
      ) : more.hint ? (
        <span id={id + "-hint"} className="hint">
          {more.hint}
        </span>
      ) : null}
    </label>
  );
}

export function manageSelect(
  key: string,
  label: string,
  options: Array<[string, string]>,
  fallback?: string,
) {
  const current = state.manage.draft[key] || fallback || "";
  const problem = state.manage.fieldErrors[key] || "";
  return (
    <label className="field">
      {label}
      <select
        key={"manage:" + key}
        data-key={"manage:" + key}
        aria-invalid={problem ? "true" : undefined}
        onChange={(event) => {
          state.manage.draft[key] = fieldValue(event);
          delete state.manage.fieldErrors[key];
          render();
        }}
      >
        {options.map(([value, text]) => (
          <option value={value} selected={value === current}>
            {text}
          </option>
        ))}
      </select>
      {problem ? (
        <span className="field-error" role="alert">
          {problem}
        </span>
      ) : null}
    </label>
  );
}

export function closeMonitorForm() {
  const draft = state.manage.draft;
  for (const key of Object.keys(draft)) {
    if (key.indexOf("monitor") === 0) delete draft[key];
  }
  state.manage.fieldErrors = {};
  state.manage.tried = null;
  state.settingsFormOpen = false;
}

export function fillMonitor(monitor: Monitor) {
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
export function monitorCheckFields(kind: string) {
  const fields: import("react").ReactNode[] = [];
  const has = (list: string[]) => list.indexOf(kind) !== -1;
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
    fields.push(manageField("monitorWarn", "Warn this many days before expiry", { numeric: true }));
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

export async function tryMonitor() {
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

export function saveMonitor(existing: boolean) {
  const draft = state.manage.draft;
  const body = monitorDraftBody();
  const errors: Record<string, string> = {};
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

export function monitorForm(saved: Monitor[] | Monitor | null) {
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
  const section = (title: string, ...fields: import("react").ReactNode[]) => (
    <fieldset className="form-section">
      <legend>{title}</legend>
      <div className="form-grid">{fields}</div>
    </fieldset>
  );
  return card(
    editing ? "Edit " + (draft.monitorName || draft.monitorId) : "Add a monitor",
    null,
    <form
      key={"monitor-form"}
      className="form-panel"
      data-key="monitor-form"
      onSubmit={(event) => {
        event.preventDefault();
        saveMonitor(
          editing ||
            (Array.isArray(saved) &&
              saved.some((monitor: Monitor) => monitor.id === (draft.monitorId || "").trim())),
        );
      }}
    >
      {section(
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
          ([["", "Choose a project"]] as Array<[string, string]>).concat(
            ids.map((id) => [id, projectName(id) || id] as [string, string]),
          ),
        ),
      )}
      <fieldset className="form-section">
        <legend>Check</legend>
        {types.length ? (
          typePicker("manage:monitorKind", kind, types, (next) => {
            draft.monitorKind = next;
            render();
          })
        ) : (
          <p className="small muted">
            {ev("installation") === "unavailable"
              ? "The check types this server can run could not be read."
              : "Reading which check types this server can run."}
          </p>
        )}
        <div className="form-grid">{monitorCheckFields(kind)}</div>
      </fieldset>
      {section(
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
      )}
      {section(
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
        <label className="check">
          <input
            key={"manage:monitorPublic"}
            type="checkbox"
            data-key="manage:monitorPublic"
            checked={draft.monitorPublic === "yes"}
            onChange={(event) => {
              draft.monitorPublic = event.target.checked ? "yes" : "";
            }}
          />
          Show on the public status page
        </label>,
      )}
      {state.manage.tried ? notice(state.manage.tried[0], state.manage.tried[1]) : null}
      <div className="form-actions">
        <button
          key={"monitor-save"}
          type="submit"
          className="primary"
          data-key="monitor-save"
          disabled={state.acting}
        >
          Save monitor
        </button>
        <button
          key={"monitor-try"}
          type="button"
          data-key="monitor-try"
          title="Runs the check once. Nothing is saved."
          disabled={state.acting || state.manage.trying}
          onClick={tryMonitor}
        >
          Try this check
        </button>
        <button
          key={"monitor-cancel"}
          type="button"
          className="quiet"
          data-key="monitor-cancel"
          onClick={() => {
            closeMonitorForm();
            state.focusReturn = "settings-form";
            render();
          }}
        >
          Cancel
        </button>
        {state.manage.trying ? (
          <span className="small muted" role="status">
            Trying the check…
          </span>
        ) : null}
      </div>
    </form>,
  );
}

/* The state of the catalog read, as the note a settings card shows
     instead of an empty list. */
export function catalogGate(title: string) {
  const read = ev("catalog");
  if (state.evidence.catalog.ok) return null;
  return card(
    title,
    null,
    <p className="empty">
      {read === "loading"
        ? "Reading the catalog\u2026"
        : sealMissing()
          ? "Not available without the catalog seal key. Nothing here is known to be empty."
          : "The catalog could not be read" +
            (state.manage.error
              ? " (" + explain(state.manage.error).replace(/\.$/, "") + ")"
              : "") +
            ". Nothing here is known to be empty."}
    </p>,
  );
}

export function catalogStale() {
  return ev("catalog") === "stale"
    ? pill("warn", L.evidenceNote(state.evidence.catalog, Date.now()))
    : null;
}

export function servicesCard() {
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
  const stateOf = (id: string, live: Monitor | undefined) => {
    if (monitorPaused(id)) return status("plain", "Paused");
    if (!live) return status("", "Not run yet");
    const availability = L.availabilityOf(live);
    return status(availability.kind, availability.label);
  };
  const pause = (id: string, paused: boolean) => (
    <button
      key={"pause:" + id}
      type="button"
      data-key={"pause:" + id}
      disabled={state.acting}
      onClick={() =>
        manageChange(
          paused ? "/v1/operator/monitors/resume" : "/v1/operator/monitors/pause",
          { id },
          paused ? "Monitor resumed." : "Monitor paused.",
        )
      }
    >
      {paused ? "Resume" : "Pause"}
    </button>
  );
  const rows = [];
  for (const project of projects) {
    const mine = monitors.filter((monitor) => monitor.project === project.id);
    const renaming = state.renaming === project.id;
    rows.push(
      <tr key={"project:" + project.id} className="group" data-key={"project:" + project.id}>
        <td colSpan={columns.length}>
          <div className="row">
            {renaming
              ? [
                  <input
                    key={"manage:rename"}
                    type="text"
                    data-key="manage:rename"
                    aria-label={"New name for " + project.name}
                    value={draft.rename === undefined ? project.name : draft.rename}
                    onInput={(event) => {
                      draft.rename = fieldValue(event);
                    }}
                  />,
                  <button
                    key={"rename-save:" + project.id}
                    type="button"
                    data-key={"rename-save:" + project.id}
                    disabled={state.acting}
                    onClick={() =>
                      manageChange(
                        "/v1/operator/projects/rename",
                        { id: project.id, name: (draft.rename || "").trim() || project.name },
                        "Project renamed.",
                        () => {
                          state.renaming = "";
                          delete draft.rename;
                        },
                      )
                    }
                  >
                    Save name
                  </button>,
                  <button
                    type="button"
                    className="quiet"
                    onClick={() => {
                      state.renaming = "";
                      delete draft.rename;
                      render();
                    }}
                  >
                    Cancel
                  </button>,
                ]
              : [
                  <span>{project.name}</span>,
                  <span className="count">{countPhrase(mine.length, "monitor", "monitors")}</span>,
                ]}
            <span className="grow" />
            {renaming
              ? null
              : [
                  <button
                    key={"rename:" + project.id}
                    type="button"
                    className="quiet"
                    data-key={"rename:" + project.id}
                    onClick={() => {
                      state.renaming = project.id;
                      delete draft.rename;
                      state.focusReturn = "manage:rename";
                      render();
                    }}
                  >
                    Rename
                  </button>,
                  <button
                    key={"remove-project:" + project.id}
                    type="button"
                    className="quiet"
                    data-key={"remove-project:" + project.id}
                    disabled={state.acting || mine.length > 0}
                    title={mine.length > 0 ? "Remove this project's monitors first" : undefined}
                    onClick={() =>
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
                      )
                    }
                  >
                    Remove project
                  </button>,
                ]}
          </div>
        </td>
      </tr>,
    );
    if (mine.length === 0) {
      rows.push(
        <tr key={"empty:" + project.id} data-key={"empty:" + project.id}>
          <td colSpan={columns.length} className="muted">
            No monitor in this project.
          </td>
        </tr>,
      );
    }
    for (const monitor of mine) {
      const live = overview.find((row) => row.id === monitor.id);
      const paused = monitorPaused(monitor.id);
      rows.push(
        <tr
          key={"service:" + monitor.id}
          data-key={"service:" + monitor.id}
          className={draft.monitorEditing === monitor.id ? "open" : ""}
        >
          {tableCells(columns, [
            [monitor.name, <span className="sub mono">{monitor.id}</span>],
            kindLabel(monitor.kind),
            <span className="mono wrap">{monitor.url || monitor.address || "\u2014"}</span>,
            duration((monitor.intervalSeconds || 60) * 1000),
            stateOf(monitor.id, live),
            [
              <button
                key={"edit:" + monitor.id}
                type="button"
                data-key={"edit:" + monitor.id}
                disabled={state.acting}
                onClick={() => fillMonitor(monitor)}
              >
                Edit
              </button>,
              pause(monitor.id, paused),
              <button
                key={"remove:" + monitor.id}
                type="button"
                className="danger"
                data-key={"remove:" + monitor.id}
                disabled={state.acting}
                onClick={() =>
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
                  )
                }
              >
                Remove
              </button>,
            ],
          ])}
        </tr>,
      );
    }
  }
  if (builtIn.length) {
    rows.push(
      <tr key={"built-in"} className="group" data-key="built-in">
        <td colSpan={columns.length}>
          Built-in monitors
          <span className="count">defined by the server configuration, not editable here</span>
        </td>
      </tr>,
    );
    for (const monitor of builtIn) {
      rows.push(
        <tr key={"service:" + monitor.id} data-key={"service:" + monitor.id}>
          {tableCells(columns, [
            [monitor.name, <span className="sub mono">{monitor.id}</span>],
            kindLabel(monitor.kind),
            <span className="muted">{projectName(monitor.projectId)}</span>,
            duration((monitor.intervalSeconds || 60) * 1000),
            stateOf(monitor.id, monitor),
            pause(monitor.id, monitor.enabled === false),
          ])}
        </tr>,
      );
    }
  }
  return [
    manageNote(),
    card(
      "Services",
      [
        <span className="count">{countPhrase(overview.length, "monitor", "monitors")}</span>,
        <span className="grow" />,
        catalogStale(),
        <a href="/setup">Set up a project</a>,
        <button
          key={"settings-form"}
          type="button"
          data-key="settings-form"
          disabled={state.settingsFormOpen}
          onClick={() => {
            closeMonitorForm();
            state.settingsFormOpen = true;
            state.focusReturn = "manage:monitorName";
            render();
          }}
        >
          Add a monitor
        </button>,
      ],
      rows.length === 0 ? (
        <p className="empty">
          No project is saved yet. <a href="/setup">Set up a project</a>
        </p>
      ) : (
        table(columns, rows)
      ),
    ),
    state.settingsFormOpen ? monitorForm(monitors) : null,
  ];
}

/* ---------------------------------------------------------------- */
/* Settings: alerts                                                  */
/* ---------------------------------------------------------------- */

export function editRoute(project: Project, route: AlertRoute) {
  const recipients = Array.isArray(route.emailRecipients) ? route.emailRecipients : [];
  Object.assign(state.manage.draft, {
    routeProject: project.id,
    recipient: route.recipient || "",
    group: route.conversation === "group" ? "yes" : "",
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

export function routeForm(project: Project) {
  const draft = state.manage.draft;
  const close = () => {
    state.manage.editingRoute = "";
    state.focusReturn = "route:" + project.id;
    render();
  };
  const group = (title: string, note: string, ...fields: import("react").ReactNode[]) => (
    <fieldset className="form-section">
      <legend>{title}</legend>
      {note ? <p className="small muted">{note}</p> : null}
      <div className="form-grid">{fields}</div>
    </fieldset>
  );
  return card(
    "Notification route for " + project.name,
    null,
    <form
      key={"route-form"}
      className="form-panel"
      data-key="route-form"
      onSubmit={(event) => {
        event.preventDefault();
        manageChange(
          "/v1/operator/routes",
          {
            project: project.id,
            recipient: (draft.recipient || "").trim(),
            conversation: draft.group === "yes" ? "group" : "direct",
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
      }}
    >
      <p className="small muted">
        The form holds the saved route. A channel left empty is saved as not configured.
      </p>
      {group(
        "Nostr",
        "Required for ordinary alerts.",
        manageField("recipient", "Recipient public key", { wide: true }),
        <label className="check">
          <input
            key={"manage:group"}
            data-key="manage:group"
            type="checkbox"
            checked={draft.group === "yes"}
            onChange={(event) => {
              draft.group = event.target.checked ? "yes" : "";
              render();
            }}
          />
          Use a group conversation
        </label>,
        draft.group === "yes" ? manageField("groupName", "Group name") : null,
      )}
      {group("Webhook", "Optional.", manageField("webhookUrl", "Webhook URL", { wide: true }))}
      {group(
        "Telegram",
        "Optional.",
        manageField("telegramCredential", "Telegram credential id"),
        manageField("telegramChat", "Telegram chat id"),
      )}
      {group(
        "Email",
        "Optional.",
        manageField("emailCredential", "Email credential id"),
        manageField("emailRecipients", "Email recipients, comma separated"),
      )}
      <div className="form-actions">
        <button
          key={"route-save"}
          type="submit"
          className="primary"
          data-key="route-save"
          disabled={state.acting}
        >
          Save route
        </button>
        <button
          key={"route-cancel"}
          type="button"
          className="quiet"
          data-key="route-cancel"
          onClick={close}
        >
          Cancel
        </button>
      </div>
    </form>,
    draft.group === "yes" ? (
      <details key={"roster"} className="settings-block" data-key="roster">
        <summary>Change the group roster</summary>
        <div className="form-panel">
          <div className="row">
            {["pending", "qualified", "committed"].map((phase, index) =>
              status(
                state.manage.rosterPhase === phase ? "info" : "plain",
                index + 1 + ". " + ["Prepare", "Qualification", "Commit"][index],
              ),
            )}
          </div>
          <p className="small muted">
            Prepare opens a new conversation for the whole roster. The current conversation stays
            active until you commit. A direct conversation is refused. A removed account keeps
            messages it already decrypted. Saving the notification route does not change the
            conversation.
          </p>
          <label className="field">
            Roster, one public key per line
            <textarea
              key={"manage:roster"}
              data-key="manage:roster"
              rows={4}
              autoComplete="off"
              spellCheck="false"
              value={draft.roster || ""}
              onInput={(event) => {
                draft.roster = fieldValue(event);
              }}
            />
          </label>
          {manageField("rosterOperation", "Transition id")}
          <div className="form-actions">
            <button type="button" disabled={state.acting} onClick={() => changeRoster("prepare")}>
              Prepare
            </button>
            <button type="button" disabled={state.acting} onClick={() => changeRoster("test")}>
              Send qualification
            </button>
            <button
              type="button"
              className="danger"
              disabled={state.acting}
              onClick={() =>
                askConfirm(
                  "Commit the roster",
                  "The new conversation becomes active. A removed account keeps messages it already decrypted.",
                  "Commit",
                  () => changeRoster("commit"),
                )
              }
            >
              Commit
            </button>
            <button
              type="button"
              className="quiet"
              disabled={state.acting}
              onClick={() => changeRoster("cancel")}
            >
              Cancel transition
            </button>
          </div>
        </div>
      </details>
    ) : null,
  );
}

export function alertsCard() {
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
    const effective = slot.data?.effective;
    const base = {
      route,
      routeState,
      now,
      credentials: state.manage.credentials,
      credentialsKnown: state.manage.credentialsKnown,
      alertsEnabled: state.overview?.alertsEnabled,
    };
    const nostrReady = (transport: string) =>
      L.channelReadiness(
        Object.assign({}, base, {
          transport,
          onboarding: slot.data,
          onboardingState: L.evidenceState(slot.evidence),
          onboardingAt: slot.evidence.observedAt,
        }),
      );
    const channels: Array<[string, string, string, L.ChannelReadiness]> = [];
    if (!effective) {
      channels.push([
        grouped ? "Nostr group" : "Nostr direct message",
        "Required",
        grouped ? "marmot" : "nip17",
        nostrReady("nostr"),
      ]);
    } else {
      if (effective.marmotEnabled) {
        channels.push([
          grouped ? "Marmot group" : "Marmot conversation",
          "Required",
          "marmot",
          nostrReady("marmot"),
        ]);
      }
      if (effective.nip17Enabled) {
        channels.push([
          "Nostr direct message",
          effective.marmotEnabled ? "Optional" : "Required",
          "nip17",
          nostrReady("nip17"),
        ]);
      }
    }
    channels.push(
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
    );
    rows.push(
      <tr key={"alerts:" + project.id} className="group" data-key={"alerts:" + project.id}>
        <td colSpan={columns.length}>
          <div className="row">
            <span>{project.name}</span>
            <span className="grow" />
            <button
              key={"route:" + project.id}
              type="button"
              className="quiet"
              data-key={"route:" + project.id}
              disabled={!state.evidence.catalog.ok}
              title={
                state.evidence.catalog.ok
                  ? undefined
                  : "The saved route could not be read, so it cannot be edited safely"
              }
              onClick={() => editRoute(project, route)}
            >
              Edit route
            </button>
          </div>
        </td>
      </tr>,
    );
    const unset: string[] = [];
    for (const [name, role, transport, ready] of channels) {
      if (ready.state === "loading") loading += 1;
      if (role === "Optional" && ready.state === "not_configured") {
        unset.push(name);
        continue;
      }
      const nostr = transport === "nip17" || transport === "marmot";
      rows.push(
        <tr
          key={"channel:" + project.id + ":" + transport}
          data-key={"channel:" + project.id + ":" + transport}
        >
          {tableCells(columns, [
            [name, <span className="sub">{role}</span>],
            ready.target ? (
              <span className="wrap">{ready.target}</span>
            ) : (
              <span className="muted">—</span>
            ),
            [
              status(ready.kind, ready.label),
              <span className="sub">
                {ready.reason}
                {nostr && (ready.state === "not_ready" || ready.state === "not_configured")
                  ? [" ", <a href="/setup">Set up a project</a>]
                  : null}
              </span>,
            ],
            <button
              key={"send-test:" + project.id + ":" + transport}
              type="button"
              data-key={"send-test:" + project.id + ":" + transport}
              disabled={state.acting || state.test.sending || !ready.canTest}
              title={
                ready.canTest
                  ? "Sends one real alert through this channel"
                  : "A test needs a channel that is ready"
              }
              onClick={() => {
                state.test.projectId = project.id;
                state.test.transport = transport;
                sendTest();
              }}
            >
              Send test
            </button>,
          ])}
        </tr>,
      );
    }
    if (unset.length) {
      rows.push(
        <tr key={"unset:" + project.id} data-key={"unset:" + project.id}>
          {tableCells(columns, [
            [unset.join(", "), <span className="sub">Optional</span>],
            <span className="muted">—</span>,
            [
              status("plain", "Not configured"),
              <span className="sub">Nothing is saved. Edit the route to add one.</span>,
            ],
            "",
          ])}
        </tr>,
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
        <span className="count">{countPhrase(projects.length, "project", "projects")}</span>,
        <span className="grow" />,
        loading ? (
          <span className="small muted" role="status">
            Checking readiness…
          </span>
        ) : null,
        catalogStale(),
      ],
      <p className="card-note">
        {"Readiness is what the server can verify now. A saved optional channel is Configured, and only a test alert shows that it delivers. A channel that is not set up is Not configured, which is not a failure." +
          (routeState === "unavailable"
            ? " The catalog could not be read, so saved routes are not known."
            : "")}
      </p>,
      projects.length === 0 ? (
        <p className="empty">
          No project is saved. <a href="/setup">Set up a project</a>
        </p>
      ) : (
        table(columns, rows)
      ),
    ),
    editing ? routeForm(editing) : null,
  ];
}

/* ---------------------------------------------------------------- */
/* Settings: credentials, installation, history                      */
/* ---------------------------------------------------------------- */

export function credentialAction(
  row: { id?: string },
  word: string,
  path: string,
  body: string,
  done: string,
  danger?: boolean,
) {
  return (
    <button
      key={word.toLowerCase() + ":" + row.id}
      type="button"
      className={danger ? "danger" : ""}
      data-key={word.toLowerCase() + ":" + row.id}
      disabled={state.acting}
      onClick={() =>
        askConfirm(word + " " + row.id, body, word, () => manageChange(path, { id: row.id }, done))
      }
    >
      {word}
    </button>
  );
}

export function credentialsCard() {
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
        <span className="count">{String(rows.length)}</span>,
        <span className="grow" />,
        catalogStale(),
      ],
      <p className="card-note">
        Secrets are sealed on the server and are never sent to this page. Only ids, purposes and
        public keys are listed.
      </p>,
      !state.manage.credentialsKnown && rows.length === 0 ? (
        <p className="empty">
          {ev("catalog") === "loading"
            ? "Reading credentials\u2026"
            : "Credentials could not be read. This is not an empty list."}
        </p>
      ) : rows.length === 0 ? (
        <p className="empty">No credential is stored.</p>
      ) : (
        table(
          columns,
          rows.map((row) => (
            <tr key={"credential:" + row.id} data-key={"credential:" + row.id}>
              {tableCells(columns, [
                <span className="mono">{row.id}</span>,
                projectName(row.projectId) || "\u2014",
                (row.purpose || "").replace(/_/g, " ") || "\u2014",
                status(row.usable ? "ok" : "warn", row.usable ? "Usable" : "Not usable"),
                row.publicKey ? (
                  <span title={row.publicKey}>{L.shortKey(row.publicKey)}</span>
                ) : (
                  "\u2014"
                ),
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
              ])}
            </tr>
          )),
        )
      ),
      <div className="card-foot">
        <span className="grow">
          A backup holds the sealed credentials. It does not include plaintext.
        </span>
        <button
          key={"credential-backup"}
          type="button"
          data-key="credential-backup"
          disabled={state.acting}
          onClick={() =>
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
            )
          }
        >
          Download credential backup
        </button>
      </div>,
    ),
  ];
}

export function switchLine(
  name: string,
  label: string,
  current: { effective?: boolean; environment?: boolean },
  variable: string,
) {
  const next = !current.effective;
  const forced = !current.environment;
  return (
    <div className="setting-row" role="group" aria-label={label}>
      <span className="signal">{label}</span>
      {status(current.effective ? "ok" : "warn", current.effective ? "On" : "Off")}
      <div className="row">
        <span className="evidence grow">
          {forced
            ? "Forced off by the server setting " + variable + ". The page cannot turn them on."
            : current.effective
              ? "Allowed by the server and by this page."
              : "Turned off from this page. The server allows them."}
        </span>
        <button
          key={"switch:" + name}
          type="button"
          data-key={"switch:" + name}
          disabled={state.acting || (forced && next)}
          title={forced && next ? variable + " is false on the server" : undefined}
          onClick={() => {
            const body: Record<string, boolean> = {};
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
          }}
        >
          {"Turn " + name + (next ? " on" : " off")}
        </button>
      </div>
    </div>
  );
}

export function installationCard() {
  const view = state.installation;
  const read = ev("installation");
  if (!view) {
    return card(
      "Installation",
      null,
      <p className="empty">
        {read === "unavailable"
          ? sealMissing()
            ? "Not available without the catalog seal key."
            : "Installation settings could not be read."
          : "Reading installation settings\u2026"}
      </p>,
    );
  }
  const rows = Array.isArray(view.settings) ? view.settings : [];
  const columns = [
    ["Setting", "mono"],
    ["Value", "wrap"],
    ["Source", ""],
  ];
  const retention =
    view.retention && typeof view.retention === "object" && !Array.isArray(view.retention)
      ? (view.retention as { failedAlertDays?: number; closedIncidentDays?: number })
      : {};
  return [
    manageNote(),
    card(
      "Installation",
      [
        <span className="grow" />,
        read === "current"
          ? null
          : pill("warn", L.evidenceNote(state.evidence.installation, Date.now())),
      ],
      <dl className="facts body">
        {fact("Runtime", typeof view.runtime === "string" ? view.runtime : "unknown")}
        {fact(
          "Version",
          <span className="mono">
            {typeof view.version === "string" ? view.version : "unspecified"}
          </span>,
        )}
        {fact(
          "Failed alerts kept",
          (typeof retention.failedAlertDays === "number" ? retention.failedAlertDays : 30) +
            " days",
        )}
        {fact(
          "Closed incidents kept",
          (typeof retention.closedIncidentDays === "number" ? retention.closedIncidentDays : 90) +
            " days",
        )}
      </dl>,
      <div className="rows">
        {view.checks && typeof view.checks === "object"
          ? switchLine(
              "checks",
              "Checks",
              view.checks as { effective?: boolean; environment?: boolean },
              "WATCHDOG_ENABLED",
            )
          : null}
        {view.alerts && typeof view.alerts === "object"
          ? switchLine(
              "alerts",
              "Alerts",
              view.alerts as { effective?: boolean; environment?: boolean },
              "ALERTS_ENABLED",
            )
          : null}
      </div>,
    ),
    card(
      "Read-only settings",
      [<span className="count">{String(rows.length)}</span>],
      <p className="card-note">
        Set in the server environment. A secret is shown only as set or not set.
      </p>,
      rows.length === 0 ? (
        <p className="empty">No setting list was returned.</p>
      ) : (
        table(
          columns,
          rows.map((row) => {
            const item = row && typeof row === "object" ? (row as Record<string, unknown>) : {};
            return tableRow(columns, [
              typeof item.name === "string" ? item.name : "",
              String(item.value ?? ""),
              typeof item.source === "string" ? item.source : "",
            ]);
          }),
        )
      ),
    ),
  ];
}

export function historyCard() {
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
        <span className="count">{String(state.manage.revisions.length)}</span>,
        <span className="grow" />,
        catalogStale(),
      ],
      state.manage.revisions.length === 0 ? (
        <p className="empty">No catalog revision is stored.</p>
      ) : (
        table(
          columns,
          state.manage.revisions.map((row) => (
            <tr key={"revision:" + String(row.id)} data-key={"revision:" + String(row.id)}>
              {tableCells(columns, [
                String(row.id),
                stamp(row.at),
                typeof row.author === "string" ? row.author : "\u2014",
                typeof row.hash === "string" ? (
                  <span title={row.hash}>{row.hash.slice(0, 12)}</span>
                ) : (
                  "\u2014"
                ),
                row.id === state.manage.revision ? (
                  status("ok", "Current")
                ) : (
                  <button
                    key={"rollback:" + row.id}
                    type="button"
                    data-key={"rollback:" + row.id}
                    disabled={state.acting}
                    onClick={() =>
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
                      )
                    }
                  >
                    Roll back
                  </button>
                ),
              ])}
            </tr>
          )),
        )
      ),
    ),
    card(
      "Archived monitor history",
      null,
      <p className="card-note">A removed monitor keeps the checks already stored for its id.</p>,
      <form
        className="form-panel"
        onSubmit={(event) => {
          event.preventDefault();
          showHistory(draft.archiveId || "");
        }}
      >
        {removed.length ? (
          <div className="row">
            <span className="small muted">Removed:</span>
            {removed.map((item) => {
              const id = typeof item === "string" ? item : item.id || "";
              return (
                <button
                  key={"archive:" + id}
                  type="button"
                  className="chip"
                  data-key={"archive:" + id}
                  onClick={() => {
                    draft.archiveId = id;
                    showHistory(id);
                  }}
                >
                  {id}
                </button>
              );
            })}
          </div>
        ) : null}
        <div className="row">
          {manageField("archiveId", "Monitor id")}
          <button type="submit" disabled={state.acting}>
            Show history
          </button>
        </div>
        {state.manage.archiveText ? (
          <p className="small wrap" role="status">
            {state.manage.archiveText}
          </p>
        ) : null}
      </form>,
    ),
  ];
}

export function settingsNav() {
  const section = state.settingsSection || "services";
  return (
    <nav className="settings-nav" aria-label="Settings">
      {[
        ["services", "Services"],
        ["alerts", "Alerts"],
        ["credentials", "Credentials"],
        ["installation", "Installation"],
        ["history", "History"],
      ].map(([id, label]) => (
        <a href={"#settings/" + id} aria-current={section === id ? "page" : undefined}>
          {label}
        </a>
      ))}
    </nav>
  );
}

export function settingsPanel() {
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
