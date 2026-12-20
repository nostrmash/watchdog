import { afterEach, describe, expect, it, vi } from "vitest";
import { beginSession, endSession, state, update } from "./operator";
import { holdCatalogBase, manageChange, operatorWrite } from "./settings-actions";
import { loadManage } from "./settings-data";

function jsonResponse(status: number, body: unknown) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

afterEach(() => {
  vi.unstubAllGlobals();
  endSession();
});

describe("configuration concurrency", () => {
  it("does not resubmit a conflicting write against a newer revision", async () => {
    beginSession();
    update((draft) => {
      draft.token = "operator-token";
      draft.manage.revision = 4;
      draft.manage.baseRevision = 4;
      draft.manage.observedRevision = 4;
    });
    const posts: Array<{ expectedRevision: unknown }> = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string, init?: RequestInit) => {
        if (String(path) === "/v1/operator/monitors/pause") {
          const body = JSON.parse(String(init?.body || "{}")) as { expectedRevision?: unknown };
          posts.push({ expectedRevision: body.expectedRevision });
          return jsonResponse(409, { error: "catalog publish conflict" });
        }
        if (String(path) === "/v1/operator/catalog") {
          return jsonResponse(200, {
            revision: 5,
            document: JSON.stringify({ projects: [{ id: "orders" }], monitors: [] }),
          });
        }
        if (String(path) === "/v1/operator/revisions") {
          return jsonResponse(200, { active: 5, revisions: [{ id: 5 }] });
        }
        if (String(path) === "/v1/operator/credentials") {
          return jsonResponse(200, { credentials: [] });
        }
        return jsonResponse(200, {});
      }),
    );
    const result = await operatorWrite("/v1/operator/monitors/pause", { id: "orders-web" });
    expect(result.status).toBe(409);
    expect(posts).toEqual([{ expectedRevision: 4 }]);
    expect(state.manage.observedRevision).toBe(5);
    expect(state.manage.baseRevision).toBe(4);
    expect(state.manage.note).toMatch(/draft is kept/);
  });

  it("keeps a dirty form on its base revision while polling observes a newer catalog", async () => {
    beginSession();
    update((draft) => {
      draft.token = "operator-token";
      draft.operator = true;
      draft.manage.revision = 4;
      draft.manage.baseRevision = 4;
      draft.settingsFormOpen = true;
      draft.manage.dirty = true;
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) => {
        if (String(path) === "/v1/operator/catalog") {
          return jsonResponse(200, {
            revision: 6,
            document: JSON.stringify({ projects: [{ id: "orders" }], monitors: [] }),
          });
        }
        if (String(path) === "/v1/operator/revisions") {
          return jsonResponse(200, { active: 6, revisions: [{ id: 6 }] });
        }
        return jsonResponse(200, { credentials: [] });
      }),
    );
    holdCatalogBase();
    await loadManage();
    expect(state.manage.baseRevision).toBe(4);
    expect(state.manage.revision).toBe(4);
    expect(state.manage.observedRevision).toBe(6);
    expect(state.manage.catalogChanged).toBe(true);
  });

  it("does not claim a lost write response left the catalog unchanged", async () => {
    beginSession();
    update((draft) => {
      draft.token = "operator-token";
      draft.manage.revision = 4;
      draft.manage.baseRevision = 4;
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) => {
        if (String(path).indexOf("/v1/operator/monitors") === 0) {
          throw new Error("network");
        }
        if (String(path) === "/v1/operator/catalog") {
          return jsonResponse(200, {
            revision: 5,
            document: JSON.stringify({ projects: [{ id: "orders" }], monitors: [] }),
          });
        }
        if (String(path) === "/v1/operator/revisions") {
          return jsonResponse(200, { active: 5, revisions: [{ id: 5 }] });
        }
        return jsonResponse(200, { credentials: [], monitors: [], projects: [] });
      }),
    );
    await manageChange("/v1/operator/monitors/pause", { id: "orders-web" }, "Monitor paused.");
    expect(state.manage.note).toMatch(/may already have been saved/);
    expect(state.manage.note).not.toMatch(/Nothing was changed/);
  });
});
