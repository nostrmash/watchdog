import type { AlertRoute, Monitor, Project } from "./types";
import { explain, explainNode, fieldValue, notice } from "../ui/core";
import { card, ev, pill, sealMissing } from "./pieces";
import { MonitorForm } from "./MonitorForm";
import { RouteForm } from "./RouteForm";
import type { RouteFormValues } from "../forms/schemas";
import * as L from "../model/model";
import { state, update } from "./store";
import * as server from "../query/server";
import {
  changeRoster,
  closeMonitorForm,
  confirmConflictOverwrite,
  manageChange,
  manageProblem,
  monitorCheckBody,
  projectIds,
  reloadConflictCatalog,
  reviewLatestConflict,
  tryMonitor,
} from "./settings-actions";

const SECRET_FIELDS = /secret|token|password|credential|key|nsec/i;

function shown(value: unknown, field?: string) {
  if (field && SECRET_FIELDS.test(field) && value != null && value !== "") return "Hidden";
  if (typeof value === "string" && /:\/\/[^/\s]+:[^/\s]+@/.test(value)) return "Hidden";
  if (value == null || value === "") return "—";
  if (Array.isArray(value)) return value.join(", ") || "—";
  if (typeof value === "boolean") return value ? "yes" : "no";
  return String(value);
}

function pushChanged(
  rows: Array<[string, string, string]>,
  field: string,
  draft: unknown,
  latest: unknown,
) {
  const left = shown(draft, field);
  const right = shown(latest, field);
  if (left === right && rows.length > 0) return;
  rows.push([field, left, right]);
}

export function conflictRows() {
  const conflict = state.manage.conflict;
  if (!conflict) return [];
  const body = conflict.body || {};
  const catalogRead = server.evidence().catalog;
  const latest =
    catalogRead.ok && !catalogRead.stale
      ? server.catalogLayer()
      : server.catalogLayer() || state.manage.observedLayer;
  const rows: Array<[string, string, string]> = [];
  const id = typeof body.id === "string" ? body.id : "";
  const projectId = typeof body.project === "string" ? body.project : "";
  const storedMonitor = (latest?.monitors || []).find((row) => row.id === id);
  const storedProject = (latest?.projects || []).find((row) => row.id === (id || projectId));
  const storedRoute = (latest?.routes || {})[projectId] as AlertRoute | undefined;
  const paused = Boolean(id && (latest?.paused || []).indexOf(id) >= 0);

  if (conflict.path.endsWith("/monitors/pause") || conflict.path.endsWith("/monitors/resume")) {
    rows.push(["Monitor", shown(id), shown(storedMonitor?.name || id)]);
    rows.push(["Paused", conflict.path.endsWith("/pause") ? "yes" : "no", paused ? "yes" : "no"]);
    return rows;
  }
  if (conflict.path.endsWith("/monitors/remove")) {
    rows.push(["Monitor", shown(storedMonitor?.name || id), storedMonitor ? "present" : "absent"]);
    return rows;
  }
  if (conflict.path.endsWith("/monitors/edit") || conflict.path === "/v1/operator/monitors") {
    pushChanged(rows, "Name", body.name, storedMonitor?.name);
    pushChanged(rows, "Project", body.project, storedMonitor?.project || storedMonitor?.projectId);
    pushChanged(rows, "Kind", body.kind, storedMonitor?.kind);
    pushChanged(rows, "URL", body.url, storedMonitor?.url);
    pushChanged(rows, "Address", body.address, storedMonitor?.address);
    pushChanged(rows, "Predicate", body.predicate, storedMonitor?.predicate);
    pushChanged(rows, "Predicate equals", body.predicateEquals, storedMonitor?.predicateEquals);
    pushChanged(rows, "Body contains", body.bodyContains, storedMonitor?.bodyContains);
    pushChanged(rows, "Expected status", body.expectedStatus, storedMonitor?.expectedStatus);
    pushChanged(rows, "Max latency", body.maxLatencyMs, storedMonitor?.maxLatencyMs);
    pushChanged(rows, "Record type", body.recordType, storedMonitor?.recordType);
    pushChanged(rows, "Expected", body.expected, storedMonitor?.expected);
    pushChanged(rows, "Warn days", body.warnDays, storedMonitor?.warnDays);
    pushChanged(rows, "SHA-256", body.sha256, storedMonitor?.sha256);
    pushChanged(rows, "Routing profile", body.routingProfile, storedMonitor?.routingProfile);
    pushChanged(rows, "Hub name", body.hubName, storedMonitor?.hubName);
    pushChanged(rows, "Hub region", body.hubRegion, storedMonitor?.hubRegion);
    pushChanged(rows, "Interval", body.intervalSeconds, storedMonitor?.intervalSeconds);
    pushChanged(rows, "Failure threshold", body.failureThreshold, storedMonitor?.failureThreshold);
    pushChanged(
      rows,
      "Recovery threshold",
      body.recoveryThreshold,
      storedMonitor?.recoveryThreshold,
    );
    pushChanged(rows, "Severity", body.severity, storedMonitor?.severity);
    pushChanged(rows, "Public", body.public, storedMonitor?.public);
    if (body.secret) {
      rows.push(["Secret", "Hidden", storedMonitor ? "stored" : "—"]);
    }
    return rows;
  }
  if (conflict.path.endsWith("/projects/rename")) {
    rows.push(["Project", shown(id), shown(storedProject?.id || id)]);
    rows.push(["Name", shown(body.name), shown(storedProject?.name)]);
    return rows;
  }
  if (conflict.path.endsWith("/routes")) {
    pushChanged(rows, "Project", projectId, projectId);
    pushChanged(rows, "Recipient", body.recipient, storedRoute?.recipient);
    pushChanged(rows, "Conversation", body.conversation, storedRoute?.conversation);
    pushChanged(rows, "Group name", body.groupName, storedRoute?.groupName);
    pushChanged(
      rows,
      "Webhook",
      body.webhookUrl ? "Hidden" : "",
      storedRoute?.webhookUrl ? "stored" : "",
    );
    pushChanged(rows, "Telegram chat", body.telegramChat, storedRoute?.telegramChat);
    if (body.telegramCredential) {
      rows.push([
        "Telegram credential",
        "Hidden",
        storedRoute?.telegramCredential ? "stored" : "—",
      ]);
    }
    if (body.emailCredential) {
      rows.push(["Email credential", "Hidden", storedRoute?.emailCredential ? "stored" : "—"]);
    }
    pushChanged(rows, "Email recipients", body.emailRecipients, storedRoute?.emailRecipients);
    return rows;
  }
  if (id) rows.push(["Target", shown(id), shown(storedMonitor?.name || storedProject?.name || id)]);
  return rows;
}

export function manageNote() {
  if (!state.manage.note && !state.manage.conflict && !state.manage.catalogChanged) return null;
  const comparison = conflictRows();
  return (
    <>
      {state.manage.note && !state.manage.conflict
        ? notice(state.manage.noteKind || "warn", explainNode(state.manage.note))
        : null}
      {state.manage.catalogChanged && !state.manage.conflict
        ? notice(
            "warn",
            "The catalog changed after this form was opened. Saving still uses revision " +
              String(state.manage.baseRevision ?? "none") +
              ". The latest stored revision is " +
              String(state.manage.observedRevision ?? "none") +
              ".",
          )
        : null}
      {state.manage.conflict ? (
        <div className="notice bad conflict-notice" role="alert">
          <div className="conflict-body">
            <p>
              Configuration revision {String(state.manage.conflict.expectedRevision ?? "none")} is
              no longer current. The reviewed revision is{" "}
              {String(state.manage.conflict.reviewedRevision ?? "unknown")}. The latest stored
              revision is {String(state.manage.conflict.observedRevision ?? "unknown")}. Your draft
              is kept and was not resent.
              {state.manage.conflict.stale
                ? " The catalog changed again after this conflict was shown. Review the newly observed revision before overwriting."
                : ""}
            </p>
            {comparison.length ? (
              <table className="conflict-compare">
                <thead>
                  <tr>
                    <th>Field</th>
                    <th>Your draft</th>
                    <th>Latest catalog</th>
                  </tr>
                </thead>
                <tbody>
                  {comparison.map(([field, draft, latest]) => (
                    <tr key={field}>
                      <td>{field}</td>
                      <td>{draft}</td>
                      <td>{latest}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            ) : null}
            <div className="row">
              <button
                type="button"
                data-key="conflict-reload"
                onClick={() => reloadConflictCatalog()}
              >
                Reload and discard local changes
              </button>
              <button
                type="button"
                data-key="conflict-edit"
                onClick={() => {
                  update((draft) => {
                    draft.manage.conflict = null;
                    draft.manage.note = "";
                  });
                }}
              >
                Return to editing
              </button>
              {state.manage.conflict.stale ? (
                <button
                  type="button"
                  data-key="conflict-review"
                  onClick={() => reviewLatestConflict()}
                >
                  Review newly observed revision
                </button>
              ) : (
                <button
                  type="button"
                  className="danger"
                  data-key="conflict-overwrite"
                  onClick={() => confirmConflictOverwrite()}
                >
                  Overwrite reviewed revision
                </button>
              )}
            </div>
          </div>
        </div>
      ) : null}
    </>
  );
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
          const value = fieldValue(event);
          const next = manageProblem(key, value);
          update((draft) => {
            draft.manage.draft[key] = value;
            if (next) draft.manage.fieldErrors[key] = next;
            else delete draft.manage.fieldErrors[key];
          });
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
          const value = fieldValue(event);
          update((draft) => {
            draft.manage.draft[key] = value;
            delete draft.manage.fieldErrors[key];
          });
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

export function routeForm(project: Project) {
  return (
    <RouteForm
      key={project.id}
      project={project}
      onSave={(values: RouteFormValues) => {
        manageChange(
          "/v1/operator/routes",
          {
            project: project.id,
            recipient: values.recipient.trim(),
            conversation: values.group ? "group" : "direct",
            groupName: values.groupName.trim(),
            webhookUrl: values.webhookUrl.trim(),
            telegramCredential: values.telegramCredential.trim(),
            telegramChat: values.telegramChat.trim(),
            emailCredential: values.emailCredential.trim(),
            emailRecipients: values.emailRecipients
              .split(",")
              .map((item) => item.trim())
              .filter(Boolean),
          },
          "Notification route saved. Direct conversation is the default.",
          () => {
            update((draft) => {
              draft.manage.editingRoute = "";
              draft.manage.dirty = false;
              draft.manage.baseRevision = draft.manage.observedRevision ?? draft.manage.revision;
              draft.manage.revision = draft.manage.baseRevision;
              if (draft.manage.observedLayer) draft.manage.layer = draft.manage.observedLayer;
              draft.manage.catalogChanged = false;
            });
          },
        );
      }}
      onRoster={(action) => {
        void changeRoster(action);
      }}
    />
  );
}

export function monitorForm(saved: Monitor[] | Monitor | null) {
  return (
    <MonitorForm
      key={state.manage.draft.monitorEditing || "new-monitor"}
      saved={saved}
      projects={projectIds()}
      onSave={(values, existing) => {
        manageChange(
          existing ? "/v1/operator/monitors/edit" : "/v1/operator/monitors",
          monitorCheckBody(values),
          "Monitor saved.",
          closeMonitorForm,
        );
      }}
      onTry={(values) => {
        void tryMonitor(values);
      }}
      onClose={() => {
        closeMonitorForm();
        update((draft) => {
          draft.focusReturn = "settings-form";
        });
      }}
    />
  );
}

/* The state of the catalog read, as the note a settings card shows
     instead of an empty list. */
export function catalogGate(title: string) {
  const read = ev("catalog");
  if (server.evidence().catalog.ok) return null;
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
    ? pill("warn", L.evidenceNote(server.evidence().catalog, Date.now()))
    : null;
}
