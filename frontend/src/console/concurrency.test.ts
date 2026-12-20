import { afterEach, describe, expect, it, vi } from "vitest";
import { beginSession, endSession, state, update } from "./operator";
import { signOut } from "./store";
import {
  confirmConflictOverwrite,
  holdCatalogBase,
  manageChange,
  operatorWrite,
} from "./settings-actions";
import { conflictRows } from "./settings-fields";
import { currentSession } from "./operator";
import { loadManage } from "./settings-data";
import { queryClient, resetOperatorQueries } from "../query/client";
import { operatorKeys } from "../query/keys";

const catalogDocument = JSON.stringify({
  version: 1,
  layer: "operator",
  projects: [{ id: "orders", name: "Orders" }],
  monitors: [],
});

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

function seedCatalog(revision: number) {
  queryClient.setQueryData(operatorKeys.catalog(currentSession()), {
    revision,
    document: catalogDocument,
  });
}

describe("configuration concurrency", () => {
  it("does not resubmit a conflicting write against a newer revision", async () => {
    beginSession();
    update((draft) => {
      draft.token = "operator-token";
      draft.manage.revision = 4;
      draft.manage.baseRevision = 4;
      draft.manage.observedRevision = 4;
      draft.manage.catalogKnown = true;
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
            document: catalogDocument,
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
      draft.manage.catalogKnown = true;
      draft.settingsFormOpen = true;
      draft.manage.dirty = true;
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) => {
        if (String(path) === "/v1/operator/catalog") {
          return jsonResponse(200, {
            revision: 6,
            document: catalogDocument,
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
      draft.manage.catalogKnown = true;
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
            document: catalogDocument,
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

  it("does not treat an unread catalog revision as an authoritative absent catalog", async () => {
    beginSession();
    update((draft) => {
      draft.token = "operator-token";
      draft.manage.catalogKnown = false;
      draft.manage.revision = null;
      draft.manage.baseRevision = null;
    });
    const posts: unknown[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (_path: string, init?: RequestInit) => {
        posts.push(init?.body);
        return jsonResponse(200, { revision: 1 });
      }),
    );
    const result = await operatorWrite("/v1/operator/monitors/pause", { id: "orders-web" });
    expect(result.data.error).toBe("catalog_revision_unknown");
    expect(posts).toEqual([]);
  });

  it("pins overwrite consent to the reviewed revision and rejects a later poll", async () => {
    beginSession();
    update((draft) => {
      draft.token = "operator-token";
      draft.manage.catalogKnown = true;
      draft.manage.revision = 4;
      draft.manage.baseRevision = 4;
      draft.manage.observedRevision = 5;
      draft.manage.conflict = {
        path: "/v1/operator/monitors/pause",
        body: { id: "orders-web" },
        done: "Monitor paused.",
        expectedRevision: 4,
        observedRevision: 5,
        reviewedRevision: 5,
        session: currentSession(),
        stale: false,
      };
    });
    seedCatalog(6);
    update((draft) => {
      draft.manage.observedRevision = 6;
      if (draft.manage.conflict) {
        draft.manage.conflict = {
          ...draft.manage.conflict,
          observedRevision: 6,
          stale: true,
        };
      }
    });
    const posts: Array<{ expectedRevision: unknown }> = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (_path: string, init?: RequestInit) => {
        const body = JSON.parse(String(init?.body || "{}")) as { expectedRevision?: unknown };
        posts.push({ expectedRevision: body.expectedRevision });
        return jsonResponse(200, { revision: 7 });
      }),
    );
    confirmConflictOverwrite();
    expect(state.confirm).toBeNull();
    expect(state.manage.conflict?.stale).toBe(true);
    expect(posts).toEqual([]);
  });

  it("overwrites only the exact reviewed revision", async () => {
    beginSession();
    update((draft) => {
      draft.token = "operator-token";
      draft.operator = true;
      draft.manage.catalogKnown = true;
      draft.manage.revision = 4;
      draft.manage.baseRevision = 4;
      draft.manage.observedRevision = 5;
      draft.manage.conflict = {
        path: "/v1/operator/monitors/pause",
        body: { id: "orders-web" },
        done: "Monitor paused.",
        expectedRevision: 4,
        observedRevision: 5,
        reviewedRevision: 5,
        session: currentSession(),
        stale: false,
      };
    });
    seedCatalog(5);
    const posts: Array<{ expectedRevision: unknown }> = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string, init?: RequestInit) => {
        if (String(path) === "/v1/operator/monitors/pause") {
          const body = JSON.parse(String(init?.body || "{}")) as { expectedRevision?: unknown };
          posts.push({ expectedRevision: body.expectedRevision });
          return jsonResponse(200, { revision: 6 });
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
        if (String(path) === "/v1/operator/catalog") {
          return jsonResponse(200, {
            revision: 6,
            document: catalogDocument,
          });
        }
        if (String(path) === "/v1/operator/revisions") {
          return jsonResponse(200, { active: 6, revisions: [{ id: 6 }] });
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
    confirmConflictOverwrite();
    expect(state.confirm?.label).toBe("Overwrite reviewed revision");
    state.confirm?.action();
    await vi.waitFor(() => {
      expect(posts).toEqual([{ expectedRevision: 5 }]);
    });
  });

  it("compares every changed monitor field and hides secrets", () => {
    beginSession();
    update((draft) => {
      draft.token = "operator-token";
      draft.manage.observedLayer = {
        projects: [{ id: "orders", name: "Orders" }],
        monitors: [
          {
            id: "orders-web",
            name: "Orders web",
            project: "orders",
            kind: "http",
            url: "https://old.example/ready",
            intervalSeconds: 60,
            failureThreshold: 2,
            recoveryThreshold: 2,
            severity: "critical",
            public: false,
            expectedStatus: 200,
            maxLatencyMs: 0,
            predicate: "/status",
            predicateEquals: "ok",
            bodyContains: "ready",
          },
        ],
      };
      draft.manage.conflict = {
        path: "/v1/operator/monitors/edit",
        body: {
          id: "orders-web",
          name: "Orders web",
          project: "orders",
          kind: "http",
          url: "https://new.example/ready",
          intervalSeconds: 120,
          failureThreshold: 3,
          recoveryThreshold: 2,
          severity: "warning",
          public: true,
          expectedStatus: 204,
          maxLatencyMs: 800,
          predicate: "/health",
          predicateEquals: "up",
          bodyContains: "live",
          secret: "probe-secret",
        },
        done: "Monitor saved.",
        expectedRevision: 4,
        observedRevision: 5,
        reviewedRevision: 5,
        session: currentSession(),
        stale: false,
      };
    });
    const rows = conflictRows();
    const fields = rows.map((row) => row[0]);
    expect(fields).toEqual(
      expect.arrayContaining([
        "URL",
        "Interval",
        "Failure threshold",
        "Severity",
        "Public",
        "Expected status",
        "Max latency",
        "Predicate",
        "Predicate equals",
        "Body contains",
        "Secret",
      ]),
    );
    expect(rows.find((row) => row[0] === "Secret")).toEqual(["Secret", "Hidden", "stored"]);
    expect(rows.find((row) => row[0] === "URL")?.[1]).toBe("https://new.example/ready");
  });

  it("does not overwrite when the catalog evidence is no longer current", () => {
    beginSession();
    update((draft) => {
      draft.token = "operator-token";
      draft.manage.catalogKnown = true;
      draft.manage.observedRevision = 5;
      draft.manage.conflict = {
        path: "/v1/operator/monitors/pause",
        body: { id: "orders-web" },
        done: "Monitor paused.",
        expectedRevision: 4,
        observedRevision: 5,
        reviewedRevision: 5,
        session: currentSession(),
        stale: false,
      };
    });
    confirmConflictOverwrite();
    expect(state.confirm).toBeNull();
    expect(state.manage.note).toMatch(/could not be confirmed/);
  });

  it("does not treat an authoritatively absent catalog as the previously held layer", () => {
    beginSession();
    update((draft) => {
      draft.token = "operator-token";
      draft.manage.layer = {
        projects: [{ id: "orders", name: "Orders" }],
        monitors: [{ id: "orders-web", name: "Orders web" }],
      };
      draft.manage.observedLayer = draft.manage.layer;
      draft.manage.conflict = {
        path: "/v1/operator/monitors/remove",
        body: { id: "orders-web" },
        done: "Monitor removed.",
        expectedRevision: 4,
        observedRevision: null,
        reviewedRevision: null,
        session: currentSession(),
        stale: false,
      };
    });
    queryClient.setQueryData(operatorKeys.catalog(currentSession()), {
      revision: null,
      document: null,
    });
    const rows = conflictRows();
    expect(rows.find((row) => row[0] === "Monitor")?.[2]).toBe("absent");
  });

  it("continues the original workflow after a successful reviewed overwrite", async () => {
    beginSession();
    let continued = false;
    update((draft) => {
      draft.token = "operator-token";
      draft.operator = true;
      draft.manage.catalogKnown = true;
      draft.manage.revision = 4;
      draft.manage.baseRevision = 4;
      draft.manage.observedRevision = 5;
      draft.settingsFormOpen = true;
      draft.manage.conflict = {
        path: "/v1/operator/monitors",
        body: { id: "orders-web" },
        done: "Monitor saved.",
        expectedRevision: 4,
        observedRevision: 5,
        reviewedRevision: 5,
        session: currentSession(),
        stale: false,
        after: () => {
          continued = true;
        },
      };
    });
    seedCatalog(5);
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) => {
        if (String(path) === "/v1/operator/monitors") {
          return jsonResponse(200, { revision: 6 });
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
        if (String(path) === "/v1/operator/catalog") {
          return jsonResponse(200, { revision: 6, document: catalogDocument });
        }
        if (String(path) === "/v1/operator/revisions") {
          return jsonResponse(200, { active: 6, revisions: [{ id: 6 }] });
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
    confirmConflictOverwrite();
    state.confirm?.action();
    await vi.waitFor(() => {
      expect(continued).toBe(true);
    });
  });
});
