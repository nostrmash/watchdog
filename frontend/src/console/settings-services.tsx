import type { Monitor } from "./types";
import * as L from "../model/model";
import { duration, countPhrase, kindLabel, tableCells, table, fieldValue } from "../ui/core";
import { card, status } from "./pieces";
import { askConfirm, projectName, state, update } from "./store";
import {
  closeMonitorForm,
  fillMonitor,
  holdCatalogBase,
  manageChange,
  monitorPaused,
} from "./settings-actions";
import { catalogGate, catalogStale, manageNote, monitorForm } from "./settings-fields";
import * as server from "../query/server";

export function servicesCard() {
  const gate = catalogGate("Services");
  if (gate) return [manageNote(), gate];
  const layer = server.manageLayer() || {};
  const projects = Array.isArray(layer.projects) ? layer.projects : [];
  const monitors = Array.isArray(layer.monitors) ? layer.monitors : [];
  const overview = server.overview()?.monitors || [];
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
                      const value = fieldValue(event);
                      update((next) => {
                        next.manage.draft.rename = value;
                      });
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
                          update((next) => {
                            next.renaming = "";
                            delete next.manage.draft.rename;
                          });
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
                      update((next) => {
                        next.renaming = "";
                        delete next.manage.draft.rename;
                      });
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
                      update((next) => {
                        next.renaming = project.id;
                        delete next.manage.draft.rename;
                        next.focusReturn = "manage:rename";
                      });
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
            holdCatalogBase();
            update((draft) => {
              draft.settingsFormOpen = true;
              draft.focusReturn = "manage:monitorName";
            });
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
