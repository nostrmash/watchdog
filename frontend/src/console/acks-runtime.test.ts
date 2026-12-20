import { afterEach, describe, expect, it, vi } from "vitest";
import { beginSession, endSession, state, update } from "./operator";
import { signOut } from "./store";
import { manageChange } from "./settings-actions";
import { sendTest } from "./store";
import { resetOperatorQueries } from "../query/client";

function jsonResponse(status: number, body: unknown) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

afterEach(() => {
  vi.unstubAllGlobals();
  resetOperatorQueries();
  signOut();
  endSession();
});

describe("mutation acknowledgement consumers", () => {
  it("does not treat a malformed HTTP 202 test alert as success", async () => {
    beginSession();
    update((draft) => {
      draft.token = "operator-token";
      draft.test.projectId = "orders";
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) => {
        if (String(path) === "/v1/diagnostics/test-alert") {
          return jsonResponse(202, { queued: true });
        }
        if (String(path) === "/v1/monitors" || String(path).indexOf("/v1/monitors?") === 0) {
          return jsonResponse(200, {
            generatedAt: 1,
            operator: true,
            monitoringEnabled: true,
            alertsEnabled: true,
            recording: true,
            projects: [],
            monitors: [],
          });
        }
        return jsonResponse(200, {
          incidents: [],
          truncated: false,
          alerts: [],
          active: 0,
          dismissed: 0,
          deliveries: [],
        });
      }),
    );
    await sendTest();
    expect(state.test.result?.[0]).toBe("bad");
    expect(state.test.result?.[1]).toMatch(/may already have been stored/);
    expect(state.test.result?.[1]).not.toMatch(/was sent/);
  });

  it("treats a catalog write with a missing acknowledgement as unconfirmed", async () => {
    beginSession();
    update((draft) => {
      draft.token = "operator-token";
      draft.manage.catalogKnown = true;
      draft.manage.revision = 4;
      draft.manage.baseRevision = 4;
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) => {
        if (String(path) === "/v1/operator/monitors/pause") {
          return jsonResponse(200, { ok: true });
        }
        if (String(path) === "/v1/operator/catalog") {
          return jsonResponse(200, {
            revision: 4,
            document: JSON.stringify({
              version: 1,
              layer: "operator",
              projects: [{ id: "orders", name: "Orders" }],
              monitors: [],
            }),
          });
        }
        if (String(path) === "/v1/operator/revisions") {
          return jsonResponse(200, { active: 4, revisions: [] });
        }
        if (String(path) === "/v1/monitors" || String(path).indexOf("/v1/monitors?") === 0) {
          return jsonResponse(200, {
            generatedAt: 1,
            operator: true,
            monitoringEnabled: true,
            alertsEnabled: true,
            recording: true,
            projects: [],
            monitors: [],
          });
        }
        return jsonResponse(200, {
          credentials: [],
          incidents: [],
          truncated: false,
          alerts: [],
          active: 0,
          dismissed: 0,
          deliveries: [],
        });
      }),
    );
    await manageChange("/v1/operator/monitors/pause", { id: "orders-web" }, "Monitor paused.");
    expect(state.manage.note).toMatch(/may already have been saved/);
    expect(state.manage.note).not.toMatch(/rejected/);
  });
});
