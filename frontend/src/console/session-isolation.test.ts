import { describe, expect, it } from "vitest";
import { beginSession, currentGeneration, currentSession, endSession } from "./operator";
import { operatorKeys } from "../query/keys";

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
});
