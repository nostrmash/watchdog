import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { fixture, FIXTURE_NAMES } from "./fixtures/dashboard/states.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const contract = JSON.parse(readFileSync(join(root, "docs/operator-api-contract.json"), "utf8"));
const {
  deliveriesSchema,
  diagnosticsSchema,
  failedAlertsSchema,
  incidentsSchema,
  overviewSchema,
  parseBody,
  transportsSchema,
} = await import("../frontend/src/api/schemas.ts");

function clone(value) {
  return JSON.parse(JSON.stringify(value));
}

function assertKeys(value, keys, label) {
  assert.equal(typeof value, "object", label);
  assert.notEqual(value, null, label);
  for (const key of keys) {
    assert.equal(Object.hasOwn(value, key), true, `${label} missing ${key}`);
  }
}

function assertEnum(value, allowed, label) {
  assert.equal(allowed.includes(value), true, `${label} has unexpected state ${value}`);
}

function assertNullableNumber(value, label) {
  assert.equal(
    value === null || (typeof value === "number" && Number.isFinite(value)),
    true,
    `${label} is not a nullable number`,
  );
}

test("dashboard fixtures keep the documented operator response keys", () => {
  for (const name of FIXTURE_NAMES) {
    const bundle = fixture(name);
    assert.equal(parseBody(overviewSchema, bundle.overview).ok, true, name);
    assertKeys(bundle.overview, contract.overview.required, `${name} overview`);
    assert.equal(typeof bundle.overview.generatedAt, "number", `${name} generatedAt`);
    assert.equal(typeof bundle.overview.operator, "boolean", `${name} operator`);
    assert.equal(typeof bundle.overview.monitoringEnabled, "boolean", `${name} monitoringEnabled`);
    assertKeys(bundle.overview.scheduler, contract.overview.schedulerRequired, `${name} scheduler`);
    if (bundle.overview.scheduler.state) {
      assertEnum(
        bundle.overview.scheduler.state,
        contract.overview.schedulerStates,
        `${name} scheduler`,
      );
    }
    if (bundle.overview.projects[0]) {
      assertKeys(bundle.overview.projects[0], contract.overview.projectRequired, `${name} project`);
    }
    if (bundle.overview.monitors[0]) {
      assertKeys(bundle.overview.monitors[0], contract.overview.monitorRequired, `${name} monitor`);
      assertKeys(
        bundle.overview.monitors[0],
        contract.overviewDays.monitorRequired,
        `${name} daily monitor`,
      );
    }
    for (const monitor of bundle.overview.monitors) {
      assert.equal(typeof monitor.enabled, "boolean", `${name} ${monitor.id} enabled`);
      assert.equal(typeof monitor.stale, "boolean", `${name} ${monitor.id} stale`);
      assertEnum(monitor.status, contract.overview.monitorStatuses, `${name} ${monitor.id} status`);
      assertNullableNumber(monitor.lastCheckAt, `${name} ${monitor.id} lastCheckAt`);
      if (monitor.security) {
        assertKeys(
          monitor.security,
          contract.overview.securityRequired,
          `${name} ${monitor.id} security`,
        );
        assertEnum(
          monitor.security.coverage,
          contract.overview.coverageStates,
          `${name} ${monitor.id} coverage`,
        );
        assert.equal(
          typeof monitor.security.advisoriesStale,
          "boolean",
          `${name} ${monitor.id} advisoriesStale`,
        );
        assertEnum(
          monitor.security.advisoriesState,
          contract.overview.feedStates,
          `${name} ${monitor.id} advisoriesState`,
        );
        if (monitor.security.coverage === "complete") {
          assert.equal(monitor.security.advisoriesStale, false, `${name} complete advisories`);
          assert.equal(monitor.security.releasesStale, false, `${name} complete releases`);
          assert.equal(monitor.security.advisoriesState, "fresh", `${name} complete advisoriesState`);
          assert.equal(monitor.security.releasesState, "fresh", `${name} complete releasesState`);
        }
      }
    }
    assertKeys(bundle.overview, contract.overviewDays.required, `${name} firstDay`);

    const incidents = { incidents: bundle.openIncidents, limit: 100, truncated: false };
    assert.equal(parseBody(incidentsSchema, incidents).ok, true, `${name} incidents`);
    assertKeys(incidents, contract.incidents.required, `${name} incidents`);
    if (bundle.openIncidents[0]) {
      assertKeys(bundle.openIncidents[0], contract.incidents.rowRequired, `${name} incident`);
    }
    for (const incident of bundle.openIncidents) {
      assertEnum(incident.status, contract.incidents.statuses, `${name} incident status`);
    }

    const failed = {
      alerts: bundle.failed,
      active: bundle.failedCounts.active,
      dismissed: bundle.failedCounts.dismissed,
    };
    assert.equal(parseBody(failedAlertsSchema, failed).ok, true, `${name} failed alerts`);
    assertKeys(failed, contract.failedAlerts.required, `${name} failed alerts`);
    if (bundle.failed[0]) {
      assertKeys(bundle.failed[0], contract.failedAlerts.rowRequired, `${name} failed alert`);
    }

    const deliveries = { deliveries: bundle.deliveries };
    assert.equal(parseBody(deliveriesSchema, deliveries).ok, true, `${name} deliveries`);
    assertKeys(deliveries, contract.deliveries.required, `${name} deliveries`);
    if (bundle.deliveries[0]) {
      assertKeys(bundle.deliveries[0], contract.deliveries.rowRequired, `${name} delivery`);
    }
    for (const delivery of bundle.deliveries) {
      assertEnum(delivery.state, contract.deliveries.states, `${name} delivery state`);
    }

    assert.equal(parseBody(diagnosticsSchema, bundle.diagnostics).ok, true, `${name} diagnostics`);
    assertKeys(bundle.diagnostics, contract.diagnostics.required, `${name} diagnostics`);
    if (bundle.diagnostics.monitors[0]) {
      assertKeys(
        bundle.diagnostics.monitors[0],
        contract.diagnostics.rowRequired,
        `${name} diagnostic`,
      );
    }

    assert.equal(parseBody(transportsSchema, bundle.transports).ok, true, `${name} transports`);
  }
});

test("a fixture overview that drops monitors is not valid evidence", () => {
  const body = { ...fixture("healthy").overview };
  delete body.monitors;
  assert.equal(parseBody(overviewSchema, body).ok, false);
});

test("matching keys with the wrong types are not healthy evidence", () => {
  const healthy = fixture("healthy").overview;
  const typed = clone(healthy);
  typed.generatedAt = "now";
  typed.monitors[0].status = "healthy";
  typed.monitors[0].stale = "no";
  assert.equal(parseBody(overviewSchema, typed).ok, false);

  const unknown = clone(healthy);
  unknown.monitors[0].status = "all-clear";
  assert.equal(parseBody(overviewSchema, unknown).ok, false);

  const staleComplete = clone(healthy);
  const secured = staleComplete.monitors.find((monitor) => monitor.security);
  assert.ok(secured, "healthy fixture includes vendor coverage");
  secured.security.coverage = "complete";
  secured.security.advisoriesStale = true;
  assert.equal(parseBody(overviewSchema, staleComplete).ok, false);

  const delivery = clone({ deliveries: fixture("notifications").deliveries });
  if (delivery.deliveries[0]) {
    delivery.deliveries[0].state = "";
    assert.equal(parseBody(deliveriesSchema, delivery).ok, false);
  }
});

test("service availability and vendor coverage remain independent evidence", () => {
  const bundle = fixture("coverage-gap");
  const alby = bundle.overview.monitors.find((monitor) => monitor.id === "sfs-alby-hub");
  const btcpay = bundle.overview.monitors.find((monitor) => monitor.id === "sfs-btcpay");
  assert.ok(alby?.security, "coverage-gap includes Alby Hub");
  assert.ok(btcpay?.security, "coverage-gap includes BTCPay");
  assert.equal(alby.status, "healthy");
  assert.equal(alby.security.coverage, "unavailable");
  assert.equal(btcpay.status, "down");
  assert.equal(btcpay.security.coverage, "unavailable");
});

test("unavailable or stale vendor coverage is not complete", () => {
  for (const name of ["coverage-gap", "stale"]) {
    const bundle = fixture(name);
    const watched = bundle.overview.monitors.filter((monitor) => monitor.security);
    assert.ok(watched.length > 0, name);
    for (const monitor of watched) {
      if (monitor.security.coverage === "complete") {
        assert.equal(monitor.security.advisoriesStale, false, name);
        assert.equal(monitor.security.releasesStale, false, name);
      } else {
        assert.notEqual(monitor.security.coverage, "complete", name);
      }
    }
  }
});
