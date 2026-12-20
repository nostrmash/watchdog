import { describe, expect, it } from "vitest";
import { readCatalogDocument } from "./contracts";
import {
  catalogSchema,
  credentialsSchema,
  deliveriesSchema,
  diagnosticsSchema,
  failedAlertsSchema,
  historySchema,
  incidentsSchema,
  installationSchema,
  onboardingSchema,
  overviewSchema,
  parseBody,
  revisionsSchema,
  transportsSchema,
  uptimeSchema,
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

  it("rejects a missing truncated flag", () => {
    expect(parseBody(incidentsSchema, { incidents: [] }).ok).toBe(false);
  });

  it("rejects an empty incident identifier", () => {
    expect(parseBody(incidentsSchema, { incidents: [{ id: "" }], truncated: false }).ok).toBe(
      false,
    );
  });

  it("treats a confirmed empty delivery list as valid", () => {
    expect(parseBody(deliveriesSchema, { deliveries: [] }).ok).toBe(true);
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

  it("rejects a missing credentials collection", () => {
    expect(parseBody(credentialsSchema, {}).ok).toBe(false);
  });

  it("rejects a missing revisions collection", () => {
    expect(parseBody(revisionsSchema, { active: 1 }).ok).toBe(false);
  });

  it("rejects history without a checks collection", () => {
    expect(parseBody(historySchema, { monitorId: "orders-web" }).ok).toBe(false);
  });

  it("rejects a history check with an invalid timestamp", () => {
    expect(
      parseBody(historySchema, {
        monitorId: "orders-web",
        checks: [{ at: "now", status: "healthy" }],
      }).ok,
    ).toBe(false);
  });
});

describe("catalog document", () => {
  const catalog = {
    version: 1,
    layer: "operator",
    projects: [{ id: "orders", name: "Orders" }],
    monitors: [
      {
        id: "orders-web",
        project: "orders",
        name: "Orders web",
        kind: "http",
        url: "https://orders.example.test/healthz",
      },
    ],
  };

  it("accepts a saved catalog with empty collections", () => {
    expect(
      readCatalogDocument(
        JSON.stringify({ version: 1, layer: "operator", projects: [], monitors: [] }),
      ),
    ).toEqual({ version: 1, layer: "operator", projects: [], monitors: [] });
  });

  it("accepts a complete operator layer", () => {
    expect(readCatalogDocument(JSON.stringify(catalog))).toEqual(catalog);
  });

  it("rejects a saved catalog with a missing monitors collection", () => {
    expect(
      readCatalogDocument(
        JSON.stringify({
          version: 1,
          layer: "operator",
          projects: [{ id: "orders", name: "Orders" }],
        }),
      ),
    ).toBeNull();
  });

  it("rejects a saved catalog with a malformed monitor row", () => {
    expect(
      readCatalogDocument(
        JSON.stringify({
          version: 1,
          layer: "operator",
          projects: [{ id: "orders", name: "Orders" }],
          monitors: [{}],
        }),
      ),
    ).toBeNull();
  });

  it("rejects a monitor that is missing a required field", () => {
    expect(
      readCatalogDocument(
        JSON.stringify({
          ...catalog,
          monitors: [{ id: "orders-web", project: "orders", name: "Orders web", kind: "http" }],
        }),
      ),
    ).toBeNull();
  });

  it("rejects an extra monitor field", () => {
    expect(
      readCatalogDocument(
        JSON.stringify({
          ...catalog,
          monitors: [{ ...catalog.monitors[0], extra: true }],
        }),
      ),
    ).toBeNull();
  });

  it("rejects duplicate monitor identifiers", () => {
    expect(
      readCatalogDocument(
        JSON.stringify({
          version: 1,
          layer: "operator",
          projects: [{ id: "orders", name: "Orders" }],
          monitors: [
            {
              id: "web",
              project: "orders",
              name: "Web",
              kind: "http",
              url: "https://orders.example.test/a",
            },
            {
              id: "web",
              project: "orders",
              name: "Web again",
              kind: "http",
              url: "https://orders.example.test/b",
            },
          ],
        }),
      ),
    ).toBeNull();
  });
});

describe("strict operational contracts", () => {
  it("rejects a delivery row without a state", () => {
    expect(parseBody(deliveriesSchema, { deliveries: [{ id: "del-1" }] }).ok).toBe(false);
  });

  it("accepts an unrecognized delivery state as evidence rather than success", () => {
    expect(
      parseBody(deliveriesSchema, { deliveries: [{ id: "del-1", state: "teleported" }] }).ok,
    ).toBe(true);
  });

  it("rejects negative or fractional failure counts", () => {
    expect(parseBody(failedAlertsSchema, { alerts: [], active: -1, dismissed: 0 }).ok).toBe(false);
    expect(parseBody(failedAlertsSchema, { alerts: [], active: 1.5, dismissed: 0 }).ok).toBe(false);
  });

  it("rejects a missing required overview boolean", () => {
    const body = { ...overview };
    delete (body as { recording?: unknown }).recording;
    expect(parseBody(overviewSchema, body).ok).toBe(false);
  });

  it("rejects a negative timestamp", () => {
    expect(parseBody(overviewSchema, { ...overview, generatedAt: -1 }).ok).toBe(false);
  });

  it("rejects duplicate monitor identifiers in the overview", () => {
    expect(
      parseBody(overviewSchema, {
        ...overview,
        monitors: [
          { id: "orders-web", enabled: true, status: "healthy" },
          { id: "orders-web", enabled: true, status: "down" },
        ],
      }).ok,
    ).toBe(false);
  });

  it("rejects invalid nested security evidence", () => {
    expect(
      parseBody(overviewSchema, {
        ...overview,
        monitors: [
          {
            id: "orders-web",
            enabled: true,
            status: "healthy",
            security: { coverage: 12 },
          },
        ],
      }).ok,
    ).toBe(false);
  });

  it("rejects an unknown monitor status", () => {
    expect(
      parseBody(overviewSchema, {
        ...overview,
        monitors: [{ id: "orders-web", enabled: true, status: "all-clear" }],
      }).ok,
    ).toBe(false);
  });

  it("rejects complete coverage that is also stale", () => {
    expect(
      parseBody(overviewSchema, {
        ...overview,
        monitors: [
          {
            id: "orders-web",
            enabled: true,
            status: "healthy",
            security: { coverage: "complete", advisoriesStale: true, releasesStale: false },
          },
        ],
      }).ok,
    ).toBe(false);
  });

  it("distinguishes an absent catalog from an incomplete envelope", () => {
    expect(parseBody(catalogSchema, { revision: null, document: null }).ok).toBe(true);
    expect(parseBody(catalogSchema, { revision: 4 }).ok).toBe(false);
    expect(parseBody(catalogSchema, { document: "{}" }).ok).toBe(false);
    expect(parseBody(catalogSchema, { revision: 4, document: "" }).ok).toBe(false);
    expect(parseBody(catalogSchema, { revision: null, document: "" }).ok).toBe(false);
  });

  it("rejects malformed nested uptime windows and delivery evidence", () => {
    expect(
      parseBody(uptimeSchema, {
        monitorId: "orders-web",
        windows: { "24h": { checks: "two" } },
        days: [],
      }).ok,
    ).toBe(false);
    expect(
      parseBody(transportsSchema, {
        contract: "watchdog-transport-evidence-v1",
        projects: [{ projectId: "orders", latestDeliveries: [{ state: "failed" }] }],
      }).ok,
    ).toBe(false);
  });

  it("accepts a valid uptime window and extra compatible fields", () => {
    expect(
      parseBody(uptimeSchema, {
        monitorId: "orders-web",
        windows: { "24h": { checks: 2, uptime: 0.5, extra: true } },
        days: [{ checks: 2, uptime: 0.5, date: "2026-12-19", dayStart: 1 }],
      }).ok,
    ).toBe(true);
  });

  it("accepts a valid empty delivery collection and extra compatible fields", () => {
    expect(parseBody(deliveriesSchema, { deliveries: [], extra: true }).ok).toBe(true);
  });

  it("rejects invalid nested transport evidence", () => {
    expect(
      parseBody(transportsSchema, {
        contract: "watchdog-transport-health-v1",
        projects: [{ projectId: "orders", transports: { marmot: { lastAcceptedMessageAt: -4 } } }],
      }).ok,
    ).toBe(false);
  });
});
