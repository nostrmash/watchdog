import { describe, expect, it } from "vitest";
import {
  deliveriesSchema,
  diagnosticsSchema,
  failedAlertsSchema,
  incidentsSchema,
  installationSchema,
  onboardingSchema,
  overviewSchema,
  parseBody,
  transportsSchema,
} from "./schemas";

const overview = {
  generatedAt: 1_700_000_000_000,
  operator: true,
  monitoringEnabled: true,
  alertsEnabled: false,
  recording: true,
  projects: [{ id: "orders", name: "Orders" }],
  monitors: [{ id: "orders-web", enabled: true, status: "healthy" }],
};

describe("overview schema", () => {
  it("accepts a complete overview", () => {
    expect(parseBody(overviewSchema, overview).ok).toBe(true);
  });

  it("rejects a missing monitors collection", () => {
    const body = { ...overview };
    delete (body as { monitors?: unknown }).monitors;
    expect(parseBody(overviewSchema, body).ok).toBe(false);
  });

  it("rejects a missing monitoringEnabled flag", () => {
    const body = { ...overview };
    delete (body as { monitoringEnabled?: unknown }).monitoringEnabled;
    expect(parseBody(overviewSchema, body).ok).toBe(false);
  });

  it("rejects a missing alertsEnabled flag", () => {
    const body = { ...overview };
    delete (body as { alertsEnabled?: unknown }).alertsEnabled;
    expect(parseBody(overviewSchema, body).ok).toBe(false);
  });

  it("rejects an invalid generatedAt timestamp", () => {
    expect(parseBody(overviewSchema, { ...overview, generatedAt: "now" }).ok).toBe(false);
  });

  it("rejects a malformed monitor row", () => {
    expect(
      parseBody(overviewSchema, {
        ...overview,
        monitors: [{ id: "orders-web", enabled: "yes", status: "healthy" }],
      }).ok,
    ).toBe(false);
  });
});

describe("incident and delivery schemas", () => {
  it("treats a confirmed empty incident list as valid", () => {
    expect(parseBody(incidentsSchema, { incidents: [], truncated: false }).ok).toBe(true);
  });

  it("rejects a missing incidents collection", () => {
    expect(parseBody(incidentsSchema, { truncated: false }).ok).toBe(false);
  });

  it("rejects a malformed incident row", () => {
    expect(parseBody(incidentsSchema, { incidents: [{ id: 12 }], truncated: false }).ok).toBe(
      false,
    );
  });

  it("rejects an incident with an invalid timestamp", () => {
    expect(
      parseBody(incidentsSchema, {
        incidents: [{ id: "inc-1", openedAt: "yesterday" }],
        truncated: false,
      }).ok,
    ).toBe(false);
  });

  it("rejects missing failed-alert counts", () => {
    expect(parseBody(failedAlertsSchema, { alerts: [] }).ok).toBe(false);
  });

  it("rejects a missing deliveries collection", () => {
    expect(parseBody(deliveriesSchema, {}).ok).toBe(false);
  });
});

describe("onboarding and installation schemas", () => {
  it("requires the effective route block", () => {
    expect(parseBody(onboardingSchema, { join: "joined" }).ok).toBe(false);
  });

  it("requires installation checks and alerts", () => {
    expect(
      parseBody(installationSchema, {
        runtime: "native",
        settings: [],
      }).ok,
    ).toBe(false);
  });

  it("rejects a missing diagnostics collection", () => {
    expect(parseBody(diagnosticsSchema, {}).ok).toBe(false);
  });

  it("rejects a missing transports collection", () => {
    expect(parseBody(transportsSchema, { contract: "watchdog-transport-health-v1" }).ok).toBe(
      false,
    );
  });
});
