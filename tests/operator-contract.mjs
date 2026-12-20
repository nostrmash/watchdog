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

function assertKeys(value, keys, label) {
  assert.equal(typeof value, "object", label);
  assert.notEqual(value, null, label);
  for (const key of keys) {
    assert.equal(Object.hasOwn(value, key), true, `${label} missing ${key}`);
  }
}

test("dashboard fixtures keep the documented operator response keys", () => {
  for (const name of FIXTURE_NAMES) {
    const bundle = fixture(name);
    assert.equal(parseBody(overviewSchema, bundle.overview).ok, true, name);
    assertKeys(bundle.overview, contract.overview.required, `${name} overview`);
    assertKeys(bundle.overview.scheduler, contract.overview.schedulerRequired, `${name} scheduler`);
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
    assertKeys(bundle.overview, contract.overviewDays.required, `${name} firstDay`);

    const incidents = { incidents: bundle.openIncidents, limit: 100, truncated: false };
    assert.equal(parseBody(incidentsSchema, incidents).ok, true, `${name} incidents`);
    assertKeys(incidents, contract.incidents.required, `${name} incidents`);
    if (bundle.openIncidents[0]) {
      assertKeys(bundle.openIncidents[0], contract.incidents.rowRequired, `${name} incident`);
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
