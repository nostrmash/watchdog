import { afterEach, describe, expect, it } from "vitest";
import { beginSession, currentSession, endSession } from "../console/operator";
import { evidenceState } from "../model/model";
import { queryClient, resetOperatorQueries } from "./client";
import { operatorKeys } from "./keys";
import { daily, evidence, firstDay, overview } from "./server";

const live = {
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

const dailyBody = {
  ...live,
  generatedAt: 1,
  firstDay: 10,
  monitors: [
    {
      id: "orders-web",
      name: "Orders web",
      projectId: "orders",
      enabled: true,
      status: "down",
      uptime: { "90d": 0.99 },
      dailyUptime: [1, 1, 0.5],
    },
    {
      id: "gone",
      name: "Removed",
      projectId: "orders",
      enabled: true,
      status: "healthy",
      dailyUptime: [1],
    },
  ],
};

function seedLive(body: unknown = live) {
  queryClient.setQueryData(operatorKeys.overview(currentSession(), false), body);
}

function seedDaily(body: unknown = dailyBody) {
  queryClient.setQueryData(operatorKeys.overview(currentSession(), true), body);
}

async function failQuery(days: boolean) {
  await queryClient
    .fetchQuery({
      queryKey: operatorKeys.overview(currentSession(), days),
      queryFn: async () => {
        throw new Error("unavailable");
      },
      staleTime: 0,
    })
    .catch(() => undefined);
}

afterEach(() => {
  resetOperatorQueries();
  endSession();
});

describe("live and historical overview freshness", () => {
  it("keeps live evidence stale when the live query fails and history stays successful", async () => {
    beginSession();
    seedLive();
    seedDaily();
    await failQuery(false);
    expect(evidenceState(evidence().overview)).toBe("stale");
    expect(evidenceState(evidence().daily)).toBe("current");
    expect(overview()?.monitors[0]?.status).toBe("healthy");
  });

  it("keeps live evidence current when the historical query fails", async () => {
    beginSession();
    seedLive();
    seedDaily();
    await failQuery(true);
    expect(evidenceState(evidence().overview)).toBe("current");
    expect(evidenceState(evidence().daily)).toBe("stale");
    expect(overview()?.monitors[0]?.dailyUptime).toEqual([1, 1, 0.5]);
  });

  it("does not let a later historical observation mask a failed live query", async () => {
    beginSession();
    seedLive();
    await new Promise((resolve) => setTimeout(resolve, 5));
    seedDaily();
    await failQuery(false);
    expect(evidence().daily.observedAt).toBeGreaterThanOrEqual(evidence().overview.observedAt);
    expect(evidenceState(evidence().overview)).toBe("stale");
    expect(evidence().overview.failed).toBe(true);
  });

  it("returns live evidence to current after the live query recovers", async () => {
    beginSession();
    seedLive();
    seedDaily();
    await failQuery(false);
    expect(evidenceState(evidence().overview)).toBe("stale");
    seedLive({ ...live, generatedAt: 3 });
    expect(evidenceState(evidence().overview)).toBe("current");
  });

  it("shows a live status change while historical uptime stays unchanged", () => {
    beginSession();
    seedLive();
    seedDaily();
    expect(overview()?.monitors[0]?.status).toBe("healthy");
    seedLive({
      ...live,
      monitors: [{ ...live.monitors[0], status: "down" }],
    });
    expect(overview()?.monitors[0]?.status).toBe("down");
    expect(overview()?.monitors[0]?.dailyUptime).toEqual([1, 1, 0.5]);
  });

  it("does not restore a deleted monitor or hide a newly added monitor", () => {
    beginSession();
    seedDaily();
    seedLive({
      ...live,
      monitors: [
        live.monitors[0],
        {
          id: "orders-api",
          name: "Orders API",
          projectId: "orders",
          enabled: true,
          status: "healthy",
        },
      ],
    });
    expect(overview()?.monitors.map((monitor) => monitor.id)).toEqual(["orders-web", "orders-api"]);
    seedLive(live);
    expect(overview()?.monitors.map((monitor) => monitor.id)).toEqual(["orders-web"]);
    expect(daily("gone").days).toBeUndefined();
  });

  it("does not treat historical data as live monitoring during partial retrieval", () => {
    beginSession();
    seedDaily();
    expect(overview()).toBeNull();
    expect(evidenceState(evidence().overview)).toBe("loading");
    seedLive();
    expect(overview()?.monitors[0]?.id).toBe("orders-web");
    expect(firstDay()).toBe(10);
  });

  it("reuses one merged projection until either source changes", () => {
    beginSession();
    seedLive();
    seedDaily();
    const first = overview();
    expect(overview()).toBe(first);
    expect(daily("orders-web").days).toEqual([1, 1, 0.5]);
    seedLive({ ...live, generatedAt: 4 });
    expect(overview()).not.toBe(first);
  });
});
