import { describe, expect, it } from "vitest";
import { operatorKeys } from "./keys";

describe("operator query keys", () => {
  it("isolates every operator read by session", () => {
    expect(operatorKeys.overview("s1", true)).not.toEqual(operatorKeys.overview("s2", true));
    expect(operatorKeys.catalog("s1")).not.toEqual(operatorKeys.catalog("s2"));
    expect(operatorKeys.onboarding("s1", "orders")).not.toEqual(
      operatorKeys.onboarding("s2", "orders"),
    );
  });
});
