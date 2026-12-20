import { afterEach, describe, expect, it, vi } from "vitest";
import { beginSession, endSession, update } from "../console/operator";
import { refresh, signOut } from "../console/store";
import { resetOperatorQueries } from "./client";
import { overview } from "./server";

const liveOverview = {
  generatedAt: 2,
  operator: true,
  monitoringEnabled: true,
  alertsEnabled: true,
  recording: true,
  projects: [{ id: "orders", name: "Orders" }],
  monitors: [
    {
      id: "orders-web",
      name: "Orders web",
      projectId: "orders",
      enabled: true,
      status: "healthy",
    },
  ],
};

const dailyOverview = {
  ...liveOverview,
  generatedAt: 1,
  firstDay: 10,
  monitors: [
    {
      id: "orders-web",
      name: "Orders web",
      projectId: "orders",
      enabled: true,
      status: "healthy",
      uptime: { "90d": 0.99 },
      dailyUptime: [1, 1, 0.5],
    },
  ],
};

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

describe("query refresh orchestration", () => {
  it("issues one ordinary poll without duplicating resources or reloading daily history", async () => {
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
        if (String(path) === "/v1/monitors?days=90") return jsonResponse(200, dailyOverview);
        if (String(path) === "/v1/monitors") return jsonResponse(200, liveOverview);
        if (String(path).indexOf("/v1/incidents") === 0) {
          return jsonResponse(200, { incidents: [], truncated: false });
        }
        if (String(path).indexOf("/v1/outbox/failed") === 0) {
          return jsonResponse(200, { alerts: [], active: 0, dismissed: 0 });
        }
        if (String(path) === "/v1/outbox/evidence") {
          return jsonResponse(200, { deliveries: [] });
        }
        if (String(path) === "/v1/operator/catalog") {
          return jsonResponse(200, {
            revision: 1,
            document: JSON.stringify({
              version: 1,
              layer: "operator",
              projects: [{ id: "orders", name: "Orders" }],
              monitors: [],
            }),
          });
        }
        if (String(path) === "/v1/operator/revisions") {
          return jsonResponse(200, { active: 1, revisions: [] });
        }
        if (String(path) === "/v1/operator/credentials") {
          return jsonResponse(200, { credentials: [] });
        }
        return jsonResponse(200, {});
      }),
    );
    await refresh(true);
    expect(paths.filter((path) => path === "/v1/monitors?days=90")).toHaveLength(1);
    paths.length = 0;
    await refresh(false);
    expect(paths).toEqual([
      "/v1/monitors",
      "/v1/incidents?status=open&limit=100",
      "/v1/incidents?status=closed&limit=100",
      "/v1/outbox/failed",
      "/v1/outbox/failed?dismissed=true",
      "/v1/outbox/evidence",
    ]);
    expect(overview()?.monitors[0]?.dailyUptime).toEqual([1, 1, 0.5]);
  });

  it("deduplicates a second refresh while the first is still running", async () => {
    beginSession();
    update((draft) => {
      draft.token = "operator-token";
      draft.operator = true;
    });
    let release: (() => void) | undefined;
    const pending = new Promise<void>((resolve) => {
      release = resolve;
    });
    const paths: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) => {
        paths.push(String(path));
        await pending;
        if (String(path) === "/v1/monitors" || String(path) === "/v1/monitors?days=90") {
          return jsonResponse(200, liveOverview);
        }
        if (String(path).indexOf("/v1/incidents") === 0) {
          return jsonResponse(200, { incidents: [], truncated: false });
        }
        if (String(path).indexOf("/v1/outbox/failed") === 0) {
          return jsonResponse(200, { alerts: [], active: 0, dismissed: 0 });
        }
        return jsonResponse(200, { deliveries: [] });
      }),
    );
    const first = refresh(true);
    const second = refresh(false);
    release?.();
    await Promise.all([first, second]);
    expect(paths.filter((path) => path === "/v1/monitors")).toHaveLength(1);
  });
});
