import * as L from "../model/model";
import { countPhrase, notice, tableCells, table } from "../ui/core";
import { card, ev, status } from "./pieces";
import { sendTest, state, update } from "./store";
import { alertProjects } from "./settings-data";
import { editRoute } from "./settings-actions";
import { catalogStale, manageNote, routeForm } from "./settings-fields";
import * as server from "../query/server";

export function alertsCard() {
  const projects = alertProjects();
  const layer = server.manageLayer() || {};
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
    const slot = server.readiness(project.id);
    const grouped = (slot.data ? slot.data.conversation : route.conversation) === "group";
    const effective = slot.data?.effective;
    const base = {
      route,
      routeState,
      now,
      credentials: server.credentials(),
      credentialsKnown: server.evidence().catalog.ok,
      alertsEnabled: server.overview()?.alertsEnabled,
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
    const roleOf = (transport: "marmot" | "nip17" | "telegram" | "webhook" | "email") => {
      const channel = effective?.channels?.[transport];
      if (channel?.required) return "Required";
      return "Optional";
    };
    const savedReady = (transport: "telegram" | "webhook" | "email") =>
      L.channelReadiness(
        Object.assign({}, base, {
          transport,
          onboarding: slot.data,
          onboardingState: L.evidenceState(slot.evidence),
          onboardingAt: slot.evidence.observedAt,
        }),
      );
    if (!effective) {
      channels.push([
        grouped ? "Nostr group" : "Nostr direct message",
        "Required",
        grouped ? "marmot" : "nip17",
        nostrReady("nostr"),
      ]);
    } else {
      channels.push(
        [
          grouped ? "Marmot group" : "Marmot conversation",
          roleOf("marmot"),
          "marmot",
          nostrReady("marmot"),
        ],
        ["Nostr direct message", roleOf("nip17"), "nip17", nostrReady("nip17")],
      );
    }
    channels.push(
      ["Telegram", roleOf("telegram"), "telegram", savedReady("telegram")],
      ["Webhook", roleOf("webhook"), "webhook", savedReady("webhook")],
      ["Email", roleOf("email"), "email", savedReady("email")],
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
              disabled={!server.evidence().catalog.ok}
              title={
                server.evidence().catalog.ok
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
                {effective?.channels?.[
                  transport as "marmot" | "nip17" | "telegram" | "webhook" | "email"
                ]?.source
                  ? " Source: " +
                    effective.channels[
                      transport as "marmot" | "nip17" | "telegram" | "webhook" | "email"
                    ]?.source +
                    "."
                  : ""}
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
                update((draft) => {
                  draft.test.projectId = project.id;
                  draft.test.transport = transport;
                });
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
        {"Readiness is what the server can verify now. A configured recipient is not a reachable recipient, a configured sender is not a usable sender identity, and relay acceptance is not device delivery. A saved optional channel is Configured, and only a test alert shows that the relay or service accepted it. A successful test does not prove a later page will arrive. A channel that is not set up is Not configured, which is not a failure." +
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
