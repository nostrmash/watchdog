import { afterEach, describe, expect, it, vi } from "vitest";
import { beginSession, currentSession, endSession, state, update } from "./operator";
import { captureSessionOp, sessionOpCurrent } from "./session-op";
import { act } from "./store";

function jsonResponse(status: number, body: unknown) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

afterEach(() => {
  vi.unstubAllGlobals();
  endSession();
});

describe("session-bound operations", () => {
  it("does not treat a later session as the owner of an earlier operation", () => {
    beginSession();
    update((draft) => {
      draft.token = "first-token";
    });
    const first = captureSessionOp();
    endSession();
    beginSession();
    update((draft) => {
      draft.token = "second-token";
    });
    expect(sessionOpCurrent(first)).toBe(false);
    expect(captureSessionOp().token).toBe("second-token");
    expect(currentSession()).not.toBe(first.session);
  });

  it("ignores a delayed mutation callback after sign-out", async () => {
    beginSession();
    update((draft) => {
      draft.token = "first-token";
      draft.overview = {
        generatedAt: 1,
        operator: true,
        monitoringEnabled: true,
        alertsEnabled: true,
        recording: true,
        projects: [],
        monitors: [],
      };
    });
    let release: (() => void) | undefined;
    const pending = new Promise<void>((resolve) => {
      release = resolve;
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        await pending;
        return jsonResponse(200, { id: "inc-1", monitorId: "orders-web", status: "acked" });
      }),
    );
    const running = act("Acknowledge", "Acknowledged.", "/v1/incidents/inc-1/ack");
    endSession();
    update((draft) => {
      draft.token = "";
      draft.message = null;
    });
    release?.();
    await running;
    expect(state.token).toBe("");
    expect(state.message).toBeNull();
  });
});
