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
});
