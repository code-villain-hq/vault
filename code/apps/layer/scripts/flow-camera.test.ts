import { describe, expect, test } from "bun:test";
import { follow, TOP, STEP } from "../src/components/flows/camera";

describe("following a step", () => {
  const view = { w: 1000, h: 475 };
  const content = { w: 1000, h: TOP + 30 + 18 * STEP };

  test("the first step of a long flow leaves the map's top at the top", () => {
    const to = follow({ x: 0, y: 0, k: 1 }, view, content, 100, TOP);
    expect(to?.y ?? 0).toBe(0);
  });

  test("the last step brings the map's bottom to the bottom, not past it", () => {
    const to = follow({ x: 0, y: 0, k: 1 }, view, content, 100, TOP + 17 * STEP);
    expect(to?.y).toBe(view.h - content.h);
  });

  test("a step in the middle is centred", () => {
    const y = TOP + 9 * STEP;
    const to = follow({ x: 0, y: 0, k: 1 }, view, content, 100, y);
    expect(to?.y).toBe(view.h / 2 - y);
  });
});
