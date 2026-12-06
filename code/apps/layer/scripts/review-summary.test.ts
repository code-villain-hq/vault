import { describe, expect, test } from "bun:test";
import { summaryParts } from "../src/lib/review-summary";

describe("a review's summary (REVW-26)", () => {
  test("shows the record's parts as they are", () => {
    const parts = [
      { repo: null, did: "Adds refunds.", points: ["An endpoint"], unrelated: null, diagram: null },
    ];
    expect(summaryParts({ summary: "Adds refunds.\n- An endpoint", parts })).toBe(parts);
  });

  test("turns an older review's repository lines into rows without points", () => {
    const old = { summary: "api: Adds refunds. It holds up.\nweb: Shows them.", parts: [] };
    expect(summaryParts(old)).toEqual([
      {
        repo: "api",
        did: "Adds refunds. It holds up.",
        points: [],
        unrelated: null,
        diagram: null,
      },
      { repo: "web", did: "Shows them.", points: [], unrelated: null, diagram: null },
    ]);
  });

  test("keeps a single repository's summary whole, colon and all", () => {
    expect(summaryParts({ summary: "Note: adds refunds.", parts: [] })).toEqual([
      { repo: null, did: "Note: adds refunds.", points: [], unrelated: null, diagram: null },
    ]);
    expect(summaryParts({ summary: "", parts: [] })).toEqual([]);
    expect(summaryParts(null)).toEqual([]);
  });
});
