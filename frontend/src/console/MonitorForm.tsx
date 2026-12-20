import { zodResolver } from "@hookform/resolvers/zod";
import { useEffect } from "react";
import { useForm } from "react-hook-form";
import { checkTypes, notice, typePicker } from "../ui/core";
import { monitorDefaults, monitorFormSchema, type MonitorFormValues } from "../forms/schemas";
import { card, ev } from "./pieces";
import { projectName, state, update } from "./store";
import type { Monitor } from "./types";
import * as server from "../query/server";

function Field({
  name,
  label,
  error,
  hint,
  wide,
  type,
  numeric,
  disabled,
  register,
}: {
  name: keyof MonitorFormValues;
  label: string;
  error?: string;
  hint?: string;
  wide?: boolean;
  type?: string;
  numeric?: boolean;
  disabled?: boolean;
  register: ReturnType<typeof useForm<MonitorFormValues>>["register"];
}) {
  const id = "manage-" + name;
  return (
    <label className={"field" + (wide ? " wide-field" : "")} htmlFor={id}>
      {label}
      <input
        id={id}
        data-key={"manage:" + name}
        type={type || "text"}
        autoComplete={type === "password" ? "new-password" : "off"}
        spellCheck="false"
        inputMode={numeric ? "numeric" : undefined}
        disabled={disabled || undefined}
        aria-invalid={error ? "true" : undefined}
        aria-describedby={error ? id + "-error" : hint ? id + "-hint" : undefined}
        {...register(name)}
      />
      {error ? (
        <span id={id + "-error"} className="field-error" role="alert">
          {error}
        </span>
      ) : hint ? (
        <span id={id + "-hint"} className="hint">
          {hint}
        </span>
      ) : null}
    </label>
  );
}

export function MonitorForm({
  saved,
  onSave,
  onTry,
  onClose,
  projects,
}: {
  saved: Monitor[] | Monitor | null;
  onSave: (values: MonitorFormValues, existing: boolean) => void;
  onTry: (values: MonitorFormValues) => void;
  onClose: () => void;
  projects: string[];
}) {
  const draft = state.manage.draft;
  const editing = Boolean(draft.monitorEditing);
  const installation = server.installation();
  const types = installation ? checkTypes(installation.runtime === "cloudflare") : [];
  const ids = projects.slice();
  if (draft.monitorProject && ids.indexOf(draft.monitorProject) === -1) {
    ids.push(draft.monitorProject);
  }
  const form = useForm<MonitorFormValues>({
    resolver: zodResolver(monitorFormSchema),
    defaultValues: monitorDefaults(draft),
    mode: "onSubmit",
  });
  const kind = form.watch("monitorKind") || "http";
  const errors = form.formState.errors;

  useEffect(() => {
    const subscription = form.watch((values) => {
      update((draft) => {
        draft.manage.dirty = true;
        for (const [key, value] of Object.entries(values)) {
          if (key === "monitorPublic") draft.manage.draft.monitorPublic = value ? "yes" : "";
          else if (typeof value === "string") draft.manage.draft[key] = value;
        }
      });
    });
    return () => subscription.unsubscribe();
  }, [form]);

  const section = (title: string, ...fields: import("react").ReactNode[]) => (
    <fieldset className="form-section">
      <legend>{title}</legend>
      <div className="form-grid">{fields}</div>
    </fieldset>
  );

  const checkFields = () => {
    const fields = [];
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
      fields.push(
        <Field
          key="monitorUrl"
          name="monitorUrl"
          label="HTTPS URL"
          wide
          error={errors.monitorUrl?.message}
          register={form.register}
        />,
      );
    }
    if (has(["tcp", "dns", "tls_expiry", "electrum"])) {
      fields.push(
        <Field
          key="monitorAddress"
          name="monitorAddress"
          label={kind === "dns" ? "DNS name" : "Host and port"}
          wide
          register={form.register}
        />,
      );
    }
    if (kind === "http_json") {
      fields.push(
        <Field
          key="monitorPredicate"
          name="monitorPredicate"
          label="JSON field, starting with /"
          register={form.register}
        />,
        <Field
          key="monitorEquals"
          name="monitorEquals"
          label="Expected value"
          register={form.register}
        />,
      );
    }
    if (kind === "http") {
      fields.push(
        <Field
          key="monitorBody"
          name="monitorBody"
          label="Text the body must contain"
          wide
          register={form.register}
        />,
        <Field
          key="monitorStatus"
          name="monitorStatus"
          label="Expected status"
          numeric
          register={form.register}
        />,
        <Field
          key="monitorLatency"
          name="monitorLatency"
          label="Latency limit in milliseconds"
          numeric
          hint="0 sets no limit."
          register={form.register}
        />,
      );
    }
    if (kind === "dns") {
      fields.push(
        <Field
          key="monitorRecord"
          name="monitorRecord"
          label="Record type"
          register={form.register}
        />,
        <Field
          key="monitorExpected"
          name="monitorExpected"
          label="Expected answer"
          register={form.register}
        />,
      );
    }
    if (kind === "tls_expiry") {
      fields.push(
        <Field
          key="monitorWarn"
          name="monitorWarn"
          label="Warn this many days before expiry"
          numeric
          register={form.register}
        />,
      );
    }
    if (kind === "blossom") {
      fields.push(
        <Field
          key="monitorSha"
          name="monitorSha"
          label="Expected SHA-256 digest"
          wide
          register={form.register}
        />,
      );
    }
    if (has(["lightning", "alby_hub", "btcpay", "http"])) {
      fields.push(
        <Field
          key="monitorSecret"
          name="monitorSecret"
          label={kind === "lightning" ? "Read-only macaroon" : "API key or token"}
          type="password"
          wide
          hint={"Stored sealed and never shown again." + (kind === "http" ? " Optional." : "")}
          register={form.register}
        />,
      );
    }
    if (kind === "alby_hub") {
      fields.push(
        <Field
          key="monitorProfile"
          name="monitorProfile"
          label="Routing profile"
          register={form.register}
        />,
        <Field key="monitorHub" name="monitorHub" label="Hub name" register={form.register} />,
        <Field
          key="monitorRegion"
          name="monitorRegion"
          label="Hub region"
          register={form.register}
        />,
      );
    }
    return fields;
  };

  return card(
    editing ? "Edit " + (draft.monitorName || draft.monitorId) : "Add a monitor",
    null,
    <form
      key={"monitor-form"}
      className="form-panel"
      data-key="monitor-form"
      onSubmit={form.handleSubmit((values) => {
        const existing =
          editing ||
          (Array.isArray(saved) && saved.some((monitor) => monitor.id === values.monitorId.trim()));
        onSave(values, Boolean(existing));
      })}
    >
      {section(
        "Identity",
        <Field
          key="monitorName"
          name="monitorName"
          label="Monitor name"
          error={errors.monitorName?.message}
          register={form.register}
        />,
        <Field
          key="monitorId"
          name="monitorId"
          label="Monitor id"
          disabled={editing}
          hint={
            editing
              ? "The id is the monitor's history and cannot change."
              : "Lowercase letters, digits and hyphens."
          }
          error={errors.monitorId?.message}
          register={form.register}
        />,
        <label className="field" key="monitorProject">
          Project
          <select
            data-key="manage:monitorProject"
            aria-invalid={errors.monitorProject ? "true" : undefined}
            {...form.register("monitorProject")}
          >
            <option value="">Choose a project</option>
            {ids.map((id) => (
              <option key={id} value={id}>
                {projectName(id) || id}
              </option>
            ))}
          </select>
          {errors.monitorProject ? (
            <span className="field-error" role="alert">
              {errors.monitorProject.message}
            </span>
          ) : null}
        </label>,
      )}
      <fieldset className="form-section">
        <legend>Check</legend>
        {types.length ? (
          typePicker("manage:monitorKind", kind, types, (next) => {
            form.setValue("monitorKind", next, { shouldDirty: true });
          })
        ) : (
          <p className="small muted">
            {ev("installation") === "unavailable"
              ? "The check types this server can run could not be read."
              : "Reading which check types this server can run."}
          </p>
        )}
        <div className="form-grid">{checkFields()}</div>
      </fieldset>
      {section(
        "Schedule",
        <Field
          key="monitorInterval"
          name="monitorInterval"
          label="Check interval in seconds"
          numeric
          hint="60 to 86400."
          error={errors.monitorInterval?.message}
          register={form.register}
        />,
        <Field
          key="monitorFailure"
          name="monitorFailure"
          label="Failures before an alert"
          numeric
          hint="1 to 10."
          error={errors.monitorFailure?.message}
          register={form.register}
        />,
        <Field
          key="monitorRecovery"
          name="monitorRecovery"
          label="Successes before recovery"
          numeric
          hint="1 to 10."
          error={errors.monitorRecovery?.message}
          register={form.register}
        />,
      )}
      {section(
        "Alerting",
        <label className="field" key="monitorSeverity">
          Severity
          <select data-key="manage:monitorSeverity" {...form.register("monitorSeverity")}>
            <option value="critical">Critical</option>
            <option value="warning">Warning</option>
          </select>
        </label>,
        <label className="check" key="monitorPublic">
          <input
            type="checkbox"
            data-key="manage:monitorPublic"
            {...form.register("monitorPublic")}
          />
          Show on the public status page
        </label>,
      )}
      {state.manage.tried ? notice(state.manage.tried[0], state.manage.tried[1]) : null}
      {form.formState.isSubmitted && !form.formState.isValid
        ? notice("bad", "Fix the marked fields. Nothing was saved.")
        : null}
      <div className="form-actions">
        <button
          key={"monitor-save"}
          type="submit"
          className="primary"
          data-key="monitor-save"
          disabled={state.acting || form.formState.isSubmitting}
        >
          Save monitor
        </button>
        <button
          key={"monitor-try"}
          type="button"
          data-key="monitor-try"
          title="Runs the check once. Nothing is saved."
          disabled={state.acting || state.manage.trying}
          onClick={() => onTry(form.getValues())}
        >
          Try this check
        </button>
        <button
          key={"monitor-cancel"}
          type="button"
          className="quiet"
          data-key="monitor-cancel"
          onClick={onClose}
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
