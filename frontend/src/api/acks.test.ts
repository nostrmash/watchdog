import { describe, expect, it } from "vitest";
import { acknowledgeMutation } from "./acks";

describe("mutation acknowledgements", () => {
  it("accepts the backend outbox acknowledgement", () => {
    expect(
      acknowledgeMutation("/v1/outbox/out-1/ack", 200, { id: "out-1", acknowledged: true }).ok,
    ).toBe(true);
  });

  it("rejects a generic object as an outbox acknowledgement", () => {
    expect(acknowledgeMutation("/v1/outbox/out-1/ack", 200, { ok: true }).ok).toBe(false);
  });

  it("accepts a catalog write revision", () => {
    expect(acknowledgeMutation("/v1/operator/monitors/pause", 200, { revision: 6 }).ok).toBe(true);
  });

  it("rejects a catalog write without a revision", () => {
    expect(acknowledgeMutation("/v1/operator/monitors/pause", 200, { ok: true }).ok).toBe(false);
  });

  it("rejects an acknowledgement for a different resource id", () => {
    expect(
      acknowledgeMutation("/v1/outbox/out-1/ack", 200, { id: "out-2", acknowledged: true }).ok,
    ).toBe(false);
  });

  it("rejects a malformed HTTP 202 test-alert body", () => {
    expect(acknowledgeMutation("/v1/diagnostics/test-alert", 202, { queued: true }).ok).toBe(false);
  });

  it("accepts a valid test-alert acknowledgement", () => {
    expect(
      acknowledgeMutation("/v1/diagnostics/test-alert", 202, {
        alertId: "alert-1",
        deliveryState: "queued",
      }).ok,
    ).toBe(true);
  });

  it("does not accept an arbitrary object for an unknown mutation path", () => {
    expect(acknowledgeMutation("/v1/unknown", 200, { ok: true }).ok).toBe(false);
  });
});
