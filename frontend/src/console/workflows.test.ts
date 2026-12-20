import { afterEach, describe, expect, it, vi } from "vitest";
import { beginSession, endSession, state, update } from "./operator";
import { dismissOlder, deliveryRows } from "./notifications";
import { undoDismissed } from "./shell";
import { actDetailed, refresh, signOut } from "./store";
import { manageChange } from "./settings-actions";
import { queryClient, resetOperatorQueries } from "../query/client";
import { operatorKeys } from "../query/keys";
import { currentSession } from "./operator";
import { seedOperatorCache } from "../query/server";

function jsonResponse(status: number, body: unknown) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

const overviewBody = {
  generatedAt: 1,
  operator: true,
  monitoringEnabled: true,
  alertsEnabled: true,
  recording: true,
  projects: [],
  monitors: [],
};

afterEach(() => {
  vi.unstubAllGlobals();
  resetOperatorQueries();
  signOut();
  endSession();
});

describe("bulk undo and dismissal reconciliation", () => {
  it("does not start a second undo while the first is still running", async () => {
    beginSession();
    update((draft) => {
      draft.token = "operator-token";
      draft.operator = true;
      draft.undoIds = ["out-1"];
    });
    let release: (() => void) | undefined;
    const pending = new Promise<void>((resolve) => {
      release = resolve;
    });
    const restores: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) => {
        if (String(path).indexOf("/restore") !== -1) {
          restores.push(String(path));
          await pending;
          return jsonResponse(200, { id: "out-1", dismissed: false });
        }
        if (String(path) === "/v1/monitors" || String(path).indexOf("/v1/monitors?") === 0) {
          return jsonResponse(200, overviewBody);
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
    const first = undoDismissed();
    const second = undoDismissed();
    release?.();
    await Promise.all([first, second]);
    expect(restores).toHaveLength(1);
  });

  it("does not offer undo identities from a count-only dismiss acknowledgement", async () => {
    beginSession();
    update((draft) => {
      draft.token = "operator-token";
      draft.operator = true;
    });
    seedOperatorCache({
      overview: overviewBody,
      failed: [{ id: "out-old", state: "failed", updatedAt: 1 }],
      dismissed: [],
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) => {
        if (String(path) === "/v1/outbox/failed/dismiss") {
          return jsonResponse(200, { dismissed: 1 });
        }
        if (String(path) === "/v1/monitors" || String(path).indexOf("/v1/monitors?") === 0) {
          return jsonResponse(200, overviewBody);
        }
        if (String(path) === "/v1/outbox/failed?dismissed=true") {
          return jsonResponse(503, { error: "unavailable" });
        }
        if (String(path).indexOf("/v1/outbox/failed") === 0) {
          return jsonResponse(200, { alerts: [], active: 0, dismissed: 1 });
        }
        return jsonResponse(200, { incidents: [], truncated: false, deliveries: [] });
      }),
    );
    dismissOlder();
    state.confirm?.action();
    await vi.waitFor(() => {
      expect(state.acting).toBe(false);
    });
    expect(state.undoIds).toEqual([]);
    expect(String(state.message?.[1] || "")).toMatch(/could not be confirmed|Undo restores only/);
  });
});

describe("final session-boundary checks", () => {
  it("does not return actionable success after the session changes during refresh", async () => {
    beginSession();
    update((draft) => {
      draft.token = "token-a";
      draft.operator = true;
    });
    let release: (() => void) | undefined;
    const pending = new Promise<void>((resolve) => {
      release = resolve;
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) => {
        if (String(path).indexOf("/ack") !== -1) {
          return jsonResponse(200, { id: "out-1", acknowledged: true });
        }
        if (String(path) === "/v1/monitors") await pending;
        if (String(path) === "/v1/monitors" || String(path).indexOf("/v1/monitors?") === 0) {
          return jsonResponse(200, overviewBody);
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
    const running = actDetailed("Dismiss", "Dismissed.", "/v1/outbox/out-1/ack");
    await vi.waitFor(() => {
      expect(state.acting).toBe(true);
    });
    await vi.waitFor(() => {
      expect(state.message?.[0]).toBe("ok");
    });
    signOut();
    beginSession();
    update((draft) => {
      draft.token = "token-b";
      draft.operator = true;
    });
    release?.();
    await expect(running).resolves.toBe("cancelled");
    expect(state.token).toBe("token-b");
  });

  it("does not report a catalog write as successful after the session changes during refresh", async () => {
    beginSession();
    update((draft) => {
      draft.token = "token-a";
      draft.operator = true;
      draft.manage.revision = 1;
      draft.manage.baseRevision = 1;
      draft.manage.catalogKnown = true;
    });
    queryClient.setQueryData(operatorKeys.catalog(currentSession()), {
      revision: 1,
      document: JSON.stringify({
        version: 1,
        layer: "operator",
        projects: [{ id: "orders", name: "Orders" }],
        monitors: [],
      }),
    });
    let release: (() => void) | undefined;
    const pending = new Promise<void>((resolve) => {
      release = resolve;
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) => {
        if (String(path) === "/v1/operator/monitors/pause") {
          return jsonResponse(200, { revision: 2 });
        }
        if (String(path) === "/v1/monitors") await pending;
        if (String(path) === "/v1/monitors" || String(path).indexOf("/v1/monitors?") === 0) {
          return jsonResponse(200, overviewBody);
        }
        if (String(path) === "/v1/operator/catalog") {
          return jsonResponse(200, {
            revision: 2,
            document: JSON.stringify({
              version: 1,
              layer: "operator",
              projects: [{ id: "orders", name: "Orders" }],
              monitors: [],
            }),
          });
        }
        return jsonResponse(200, {
          revisions: [],
          credentials: [],
          incidents: [],
          truncated: false,
          alerts: [],
          deliveries: [],
        });
      }),
    );
    const running = manageChange("/v1/operator/monitors/pause", { id: "orders-web" }, "Paused.");
    await vi.waitFor(() => {
      expect(state.acting).toBe(true);
    });
    signOut();
    beginSession();
    update((draft) => {
      draft.token = "token-b";
    });
    release?.();
    await expect(running).resolves.toBe(false);
  });
});

describe("delivery summary evidence", () => {
  it("does not count a reconciled failure as accepted by the relay", () => {
    beginSession();
    seedOperatorCache({
      overview: overviewBody,
      deliveries: [{ id: "out-1", state: "relay_accepted", updatedAt: 2 }],
      failed: [{ id: "out-1", state: "failed", updatedAt: 2 }],
    });
    queryClient.setQueryData(operatorKeys.failed(currentSession(), true), {
      alerts: [],
      active: 1,
      dismissed: 0,
    });
    const rows = deliveryRows();
    expect(rows.rows.find((row) => row.id === "out-1")?.state).toBe("failed");
    expect(rows.rows.filter((row) => row.state === "relay_accepted")).toHaveLength(0);
  });
});

describe("historical refresh isolation", () => {
  it("still reads incidents after the historical overview fails", async () => {
    beginSession();
    update((draft) => {
      draft.token = "operator-token";
      draft.operator = true;
    });
    const paths: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) => {
        paths.push(String(path));
        if (String(path) === "/v1/monitors?days=90")
          return jsonResponse(503, { error: "unavailable" });
        if (String(path) === "/v1/monitors") return jsonResponse(200, overviewBody);
        if (String(path).indexOf("/v1/incidents") === 0) {
          return jsonResponse(200, { incidents: [], truncated: false });
        }
        if (String(path).indexOf("/v1/outbox/failed") === 0) {
          return jsonResponse(200, { alerts: [], active: 0, dismissed: 0 });
        }
        return jsonResponse(200, { deliveries: [] });
      }),
    );
    await refresh(true);
    expect(paths).toContain("/v1/incidents?status=open&limit=100");
    expect(paths).toContain("/v1/outbox/evidence");
  });
});
