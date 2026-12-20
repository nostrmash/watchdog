import { describe, expect, it } from "vitest";
import {
  applyEvidence,
  availabilityOf,
  deliveryPosture,
  emptyEvidence,
  reconcileDeliveryEvidence,
} from "./model";

const current = applyEvidence(emptyEvidence(), { ok: true }, 1000);
const stale = applyEvidence(current, { ok: false }, 2000);

describe("delivery reconciliation", () => {
  it("does not let a stale dismissal hide a current active failure", () => {
    const result = reconcileDeliveryEvidence({
      attempts: current,
      failures: current,
      dismissed: stale,
      rows: [{ id: "out-1", state: "failed" }],
      failed: [{ id: "out-1", state: "failed" }],
      dismissedRows: [{ id: "out-1", state: "failed" }],
    });
    expect(result.rows[0]?.state).toBe("failed");
  });

  it("keeps a restored failure visible when historical attempts still look dismissed", () => {
    const result = reconcileDeliveryEvidence({
      attempts: stale,
      failures: current,
      dismissed: current,
      rows: [{ id: "out-1", state: "failed", dismissedAt: 900 }],
      failed: [{ id: "out-1", state: "failed" }],
      dismissedRows: [],
    });
    expect(result.rows[0]?.state).toBe("failed");
  });

  it("keeps a retrying attempt visible while the failure list is still current", () => {
    const result = reconcileDeliveryEvidence({
      attempts: current,
      failures: current,
      dismissed: current,
      rows: [{ id: "out-1", state: "retrying" }],
      failed: [{ id: "out-1", state: "failed" }],
      dismissedRows: [],
    });
    expect(result.rows[0]?.state).toBe("uncertain");
    expect(result.uncertain).toBe(true);
  });

  it("marks contradictory current sources as uncertain", () => {
    const result = reconcileDeliveryEvidence({
      attempts: current,
      failures: current,
      dismissed: current,
      rows: [{ id: "out-1", state: "failed" }],
      failed: [{ id: "out-1" }],
      dismissedRows: [{ id: "out-1" }],
    });
    expect(result.uncertain).toBe(true);
    expect(result.rows[0]?.state).toBe("uncertain");
  });

  it("does not map an unrecognized delivery state back to a healthy outcome", () => {
    const result = reconcileDeliveryEvidence({
      attempts: current,
      failures: current,
      dismissed: current,
      rows: [{ id: "out-1", state: "teleported" }],
      failed: [],
      dismissedRows: [],
    });
    expect(result.rows[0]?.state).toBe("uncertain");
    expect(result.uncertain).toBe(true);
  });

  it("marks a queued attempt that also has a current terminal failure as uncertain", () => {
    const result = reconcileDeliveryEvidence({
      attempts: current,
      failures: current,
      dismissed: current,
      rows: [{ id: "out-1", state: "queued" }],
      failed: [{ id: "out-1", state: "failed" }],
      dismissedRows: [],
    });
    expect(result.rows[0]?.state).toBe("uncertain");
    expect(result.uncertain).toBe(true);
  });

  it("includes a current failure that is outside the attempt window", () => {
    const result = reconcileDeliveryEvidence({
      attempts: current,
      failures: current,
      dismissed: current,
      rows: [{ id: "out-2", state: "relay_accepted" }],
      failed: [{ id: "out-1", state: "failed" }],
      dismissedRows: [],
    });
    expect(result.rows.some((row) => row.id === "out-1" && row.state === "failed")).toBe(true);
  });
});

describe("unrecognized evidence", () => {
  it("does not call an unrecognized monitor status healthy", () => {
    expect(availabilityOf({ enabled: true, status: "teleported" }).label).toBe("Unrecognized");
  });

  it("does not call an unrecognized delivery state clear", () => {
    const posture = deliveryPosture(
      {
        attempts: current,
        failures: current,
        rows: [{ id: "del-1", state: "teleported" }],
        failed: [],
        failedCounts: { active: 0 },
      },
      1000,
    );
    expect(posture.label).toBe("Unrecognized");
    expect(posture.kind).toBe("warn");
  });

  it("does not call a capped attempt window clear when no problem is visible", () => {
    const rows = Array.from({ length: 40 }, (_, index) => ({
      id: "del-" + index,
      state: "relay_accepted",
    }));
    const posture = deliveryPosture(
      {
        attempts: current,
        failures: current,
        dismissed: current,
        rows,
        failed: [],
        dismissedRows: [],
        failedCounts: { active: 0 },
        limit: 40,
      },
      1000,
    );
    expect(posture.label).toBe("Uncertain");
    expect(posture.badge?.text).toBe("?");
  });

  it("keeps a navigation badge when evidence is uncertain and the known count is zero", () => {
    const posture = deliveryPosture(
      {
        attempts: current,
        failures: current,
        dismissed: current,
        rows: [{ id: "del-1", state: "teleported" }],
        failed: [],
        failedCounts: { active: 0 },
      },
      1000,
    );
    expect(posture.total).toBe(0);
    expect(posture.badge?.text).toBe("?");
  });
});
