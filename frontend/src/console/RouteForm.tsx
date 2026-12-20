import { zodResolver } from "@hookform/resolvers/zod";
import { useEffect } from "react";
import { useForm } from "react-hook-form";
import { fieldValue } from "../ui/core";
import { routeDefaults, routeFormSchema, type RouteFormValues } from "../forms/schemas";
import { card, status } from "./pieces";
import { askConfirm, state, update } from "./store";
import type { Project } from "./types";

export function RouteForm({
  project,
  onSave,
  onRoster,
}: {
  project: Project;
  onSave: (values: RouteFormValues) => void;
  onRoster: (action: string) => void;
}) {
  const draft = state.manage.draft;
  const form = useForm<RouteFormValues>({
    resolver: zodResolver(routeFormSchema),
    defaultValues: routeDefaults(draft),
  });
  const group = form.watch("group");
  const errors = form.formState.errors;

  useEffect(() => {
    const subscription = form.watch((values) => {
      update((draft) => {
        draft.manage.dirty = true;
        draft.manage.draft.recipient = values.recipient || "";
        draft.manage.draft.group = values.group ? "yes" : "";
        draft.manage.draft.groupName = values.groupName || "";
        draft.manage.draft.webhookUrl = values.webhookUrl || "";
        draft.manage.draft.telegramCredential = values.telegramCredential || "";
        draft.manage.draft.telegramChat = values.telegramChat || "";
        draft.manage.draft.emailCredential = values.emailCredential || "";
        draft.manage.draft.emailRecipients = values.emailRecipients || "";
      });
    });
    return () => subscription.unsubscribe();
  }, [form]);

  const close = () => {
    update((draft) => {
      draft.manage.editingRoute = "";
      draft.manage.dirty = false;
      draft.manage.baseRevision = draft.manage.observedRevision ?? draft.manage.revision;
      draft.manage.revision = draft.manage.baseRevision;
      if (draft.manage.observedLayer) draft.manage.layer = draft.manage.observedLayer;
      draft.manage.catalogChanged = false;
      draft.focusReturn = "route:" + project.id;
    });
  };
  const section = (title: string, note: string, ...fields: import("react").ReactNode[]) => (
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
      onSubmit={form.handleSubmit((values) => {
        onSave(values);
      })}
    >
      <p className="small muted">
        The form holds the saved route. A channel left empty is saved as not configured.
      </p>
      {section(
        "Nostr",
        "Required for ordinary alerts.",
        <label className="field wide-field" key="recipient">
          Recipient public key
          <input
            data-key="manage:recipient"
            autoComplete="off"
            spellCheck="false"
            {...form.register("recipient")}
          />
        </label>,
        <label className="check" key="group">
          <input data-key="manage:group" type="checkbox" {...form.register("group")} />
          Use a group conversation
        </label>,
        group ? (
          <label className="field" key="groupName">
            Group name
            <input data-key="manage:groupName" autoComplete="off" {...form.register("groupName")} />
          </label>
        ) : null,
      )}
      {section(
        "Webhook",
        "Optional.",
        <label className="field wide-field" key="webhookUrl">
          Webhook URL
          <input
            data-key="manage:webhookUrl"
            autoComplete="off"
            spellCheck="false"
            aria-invalid={errors.webhookUrl ? "true" : undefined}
            {...form.register("webhookUrl")}
          />
          {errors.webhookUrl ? (
            <span className="field-error" role="alert">
              {errors.webhookUrl.message}
            </span>
          ) : null}
        </label>,
      )}
      {section(
        "Telegram",
        "Optional.",
        <label className="field" key="telegramCredential">
          Telegram credential id
          <input data-key="manage:telegramCredential" {...form.register("telegramCredential")} />
        </label>,
        <label className="field" key="telegramChat">
          Telegram chat id
          <input data-key="manage:telegramChat" {...form.register("telegramChat")} />
        </label>,
      )}
      {section(
        "Email",
        "Optional.",
        <label className="field" key="emailCredential">
          Email credential id
          <input data-key="manage:emailCredential" {...form.register("emailCredential")} />
        </label>,
        <label className="field" key="emailRecipients">
          Email recipients, comma separated
          <input data-key="manage:emailRecipients" {...form.register("emailRecipients")} />
        </label>,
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
    group ? (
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
                const value = fieldValue(event);
                update((next) => {
                  next.manage.draft.roster = value;
                });
              }}
            />
          </label>
          <label className="field">
            Transition id
            <input
              data-key="manage:rosterOperation"
              value={draft.rosterOperation || ""}
              onInput={(event) => {
                const value = fieldValue(event);
                update((next) => {
                  next.manage.draft.rosterOperation = value;
                });
              }}
            />
          </label>
          <div className="form-actions">
            <button type="button" disabled={state.acting} onClick={() => onRoster("prepare")}>
              Prepare
            </button>
            <button type="button" disabled={state.acting} onClick={() => onRoster("test")}>
              Send qualification
            </button>
            <button
              type="button"
              className="danger"
              data-key="roster-commit"
              disabled={state.acting}
              onClick={() =>
                askConfirm(
                  "Commit the roster",
                  "The new conversation becomes active. A removed account keeps messages it already decrypted.",
                  "Commit",
                  () => onRoster("commit"),
                )
              }
            >
              Commit
            </button>
            <button
              type="button"
              className="quiet"
              disabled={state.acting}
              onClick={() => onRoster("cancel")}
            >
              Cancel transition
            </button>
          </div>
        </div>
      </details>
    ) : null,
  );
}
