import { describe, it, expect } from "vitest";
import { formatLatency } from "./latency";

describe("formatLatency", () => {
  it("shows a sub-millisecond latency as below 1 ms", () => {
    expect(formatLatency(0)).toBe("<1 ms");
  });

  it("shows whole milliseconds with their unit", () => {
    expect(formatLatency(1)).toBe("1 ms");
    expect(formatLatency(23)).toBe("23 ms");
  });
});
