import { afterEach, describe, expect, it, vi } from "vitest";
import {
  beginSession,
  currentGeneration,
  currentSession,
  endSession,
  state,
  update,
} from "./operator";
import { operatorKeys } from "../query/keys";
import { dismissSelected } from "./notifications";
import { loadAlertReadiness } from "./settings-data";
import { act, refresh, signOut } from "./store";
import { captureSessionOp, sessionOpCurrent } from "./session-op";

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

describe("session isolation", () => {
  it("starts a new generation and session so a late answer cannot write", () => {
    beginSession();
    const firstSession = currentSession();
    const firstGeneration = currentGeneration();
    endSession();
    expect(currentSession()).toBe("anonymous");
    expect(currentGeneration()).not.toBe(firstGeneration);
    beginSession();
    expect(currentSession()).not.toBe(firstSession);
    expect(operatorKeys.overview(currentSession(), true)).not.toEqual(
      operatorKeys.overview(firstSession, true),
    );
  });

  it("does not let session A issue a later privileged request under session B", async () => {
    beginSession();
    update((draft) => {
      draft.token = "token-a";
      draft.operator = true;
    });
    const first = captureSessionOp();
    const seen: string[] = [];
    let release: (() => void) | undefined;
    const pending = new Promise<void>((resolve) => {
      release = resolve;
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (_path: string, init?: RequestInit) => {
        seen.push(String((init?.headers as Headers | undefined)?.get?.("authorization") || ""));
        await pending;
        return jsonResponse(200, {
          id: "out-1",
          acknowledged: true,
        });
      }),
    );
    const running = act("Dismiss", "Dismissed.", "/v1/outbox/out-1/ack");
    signOut();
    beginSession();
    update((draft) => {
      draft.token = "token-b";
    });
    release?.();
    await running;
    expect(sessionOpCurrent(first)).toBe(false);
    expect(seen.every((value) => value === "Bearer token-a" || value === "")).toBe(true);
    expect(state.token).toBe("token-b");
    expect(state.undoIds).toEqual([]);
  });

  it("does not expire a newer session when an old 401 arrives late", async () => {
    beginSession();
    update((draft) => {
      draft.token = "token-a";
      draft.operator = true;
      draft.overview = {
        generatedAt: 1,
        operator: true,
        monitoringEnabled: true,
        alertsEnabled: true,
        recording: true,
        projects: [{ id: "orders", name: "Orders" }],
        monitors: [],
      };
      draft.manage.layer = { projects: [{ id: "orders", name: "Orders" }], monitors: [] };
    });
    let release: (() => void) | undefined;
    const pending = new Promise<void>((resolve) => {
      release = resolve;
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        await pending;
        return jsonResponse(401, { error: "unauthorized" });
      }),
    );
    const running = loadAlertReadiness();
    signOut();
    beginSession();
    update((draft) => {
      draft.token = "token-b";
      draft.operator = true;
    });
    release?.();
    await running;
    expect(state.token).toBe("token-b");
    expect(currentSession()).not.toBe("anonymous");
  });

  it("ignores an old mutation success after a new session begins", async () => {
    beginSession();
    update((draft) => {
      draft.token = "token-a";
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
        return jsonResponse(200, { id: "out-1", acknowledged: true });
      }),
    );
    const running = act("Dismiss", "Dismissed.", "/v1/outbox/out-1/ack");
    signOut();
    beginSession();
    update((draft) => {
      draft.token = "token-b";
      draft.message = null;
    });
    release?.();
    await running;
    expect(state.token).toBe("token-b");
    expect(state.message).toBeNull();
    expect(state.undoIds).toEqual([]);
  });

  it("does not restore dashboard evidence from an old secondary refresh", async () => {
    beginSession();
    update((draft) => {
      draft.token = "token-a";
      draft.operator = true;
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
      vi.fn(async (path: string) => {
        if (String(path).indexOf("/v1/incidents") === 0) await pending;
        if (String(path).indexOf("/v1/monitors") === 0) {
          return jsonResponse(200, {
            generatedAt: 1,
            operator: true,
            monitoringEnabled: true,
            alertsEnabled: true,
            recording: true,
            projects: [],
            monitors: [],
          });
        }
        return jsonResponse(200, { incidents: [], truncated: false, alerts: [], deliveries: [] });
      }),
    );
    const running = refresh(false);
    signOut();
    release?.();
    await running;
    expect(state.token).toBe("");
    expect(state.overview).toBeNull();
    expect(state.openIncidents).toEqual([]);
  });

  it("clears sensitive UI and cached operator data on sign-out", () => {
    beginSession();
    update((draft) => {
      draft.token = "token-a";
      draft.overview = {
        generatedAt: 1,
        operator: true,
        monitoringEnabled: true,
        alertsEnabled: true,
        recording: true,
        projects: [],
        monitors: [],
      };
      draft.undoIds = ["out-1"];
      draft.dismissPick = { "out-1": true };
      draft.settingsFormOpen = true;
      draft.renaming = "orders";
      draft.confirm = { title: "Remove", body: "Remove", label: "Remove", action: () => {} };
      draft.test.result = ["ok", "sent"];
      draft.manage.draft.monitorName = "Orders";
      draft.manage.conflict = {
        path: "/v1/operator/monitors",
        body: {},
        done: "saved",
        expectedRevision: 1,
        observedRevision: 2,
        reviewedRevision: 2,
        session: currentSession(),
        stale: false,
      };
    });
    signOut("Signed out.");
    expect(state.token).toBe("");
    expect(state.overview).toBeNull();
    expect(state.undoIds).toEqual([]);
    expect(Object.keys(state.dismissPick)).toEqual([]);
    expect(state.settingsFormOpen).toBe(false);
    expect(state.renaming).toBe("");
    expect(state.confirm).toBeNull();
    expect(state.test.result).toBeNull();
    expect(Object.keys(state.manage.draft)).toEqual([]);
    expect(state.manage.conflict).toBeNull();
    expect(state.signInError).toBe("Signed out.");
  });
});

describe("bulk dismiss isolation", () => {
  it("records undo only for dismissals confirmed in the originating session", async () => {
    beginSession();
    update((draft) => {
      draft.token = "token-a";
      draft.failed = [
        { id: "out-1", state: "failed" },
        { id: "out-2", state: "failed" },
      ];
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) => {
        if (String(path).indexOf("/out-1/ack") !== -1) {
          return jsonResponse(200, { id: "out-1", acknowledged: true });
        }
        if (String(path).indexOf("/out-2/ack") !== -1) {
          return jsonResponse(500, { error: "internal_error" });
        }
        return jsonResponse(200, {
          generatedAt: 1,
          operator: true,
          monitoringEnabled: true,
          alertsEnabled: true,
          recording: true,
          projects: [],
          monitors: [],
          incidents: [],
          truncated: false,
          alerts: [],
          active: 0,
          dismissed: 0,
          deliveries: [],
        });
      }),
    );
    dismissSelected(["out-1", "out-2"]);
    const pending = state.confirm;
    expect(pending).toBeTruthy();
    pending?.action();
    await vi.waitFor(() => {
      expect(state.acting).toBe(false);
    });
    expect(state.undoIds).toEqual(["out-1"]);
  });

  it("does not let a bulk dismiss continue under a later session", async () => {
    beginSession();
    update((draft) => {
      draft.token = "token-a";
      draft.operator = true;
      draft.failed = [
        { id: "out-1", state: "failed" },
        { id: "out-2", state: "failed" },
      ];
    });
    const seen: string[] = [];
    let release: (() => void) | undefined;
    const pending = new Promise<void>((resolve) => {
      release = resolve;
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string, init?: RequestInit) => {
        seen.push(String((init?.headers as Headers | undefined)?.get?.("authorization") || ""));
        if (String(path).indexOf("/out-1/ack") !== -1) {
          await pending;
          return jsonResponse(200, { id: "out-1", acknowledged: true });
        }
        return jsonResponse(200, { id: "out-2", acknowledged: true });
      }),
    );
    dismissSelected(["out-1", "out-2"]);
    const confirm = state.confirm;
    expect(confirm).toBeTruthy();
    const running = Promise.resolve(confirm?.action());
    await vi.waitFor(() => {
      expect(seen.length).toBeGreaterThan(0);
    });
    signOut();
    beginSession();
    update((draft) => {
      draft.token = "token-b";
      draft.operator = true;
      draft.undoIds = [];
      draft.message = null;
    });
    release?.();
    await running;
    expect(seen.every((value) => value === "Bearer token-a" || value === "")).toBe(true);
    expect(seen.some((value) => value === "Bearer token-b")).toBe(false);
    expect(state.token).toBe("token-b");
    expect(state.undoIds).toEqual([]);
    expect(state.message).toBeNull();
  });
});
