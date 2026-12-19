import { describe, expect, test } from "bun:test";
import { layout, rows } from "../src/components/flows/layout";
import { mapMermaid } from "../src/lib/flows";
import type { Flow } from "../src/lib/types-flows";

describe("a map's rows", () => {
  test("a service sits one row under its nearest caller", () => {
    // web → gateway → auth, gateway → booking → queue → mailer → auth
    const r = rows(6, [
      [0, 1],
      [1, 2],
      [1, 3],
      [3, 4],
      [4, 5],
      [5, 2],
    ]);
    expect(r).toEqual([0, 1, 2, 2, 3, 4]);
  });

  test("a cycle nothing calls into still gets rows", () => {
    expect(
      rows(2, [
        [0, 1],
        [1, 0],
      ]),
    ).toEqual([0, 1]);
  });

  test("a service that calls itself is in the first row", () => {
    expect(rows(1, [[0, 0]])).toEqual([0]);
  });
});

const call = (service: number, to: number, via: "http" | "queue") => ({
  service,
  to,
  via,
  title: "t",
  what: "w",
  data: [],
  routes: [],
});

const map = {
  title: "Backends",
  services: [
    { name: "Web", kind: "web" },
    { name: "API", kind: "service" },
    { name: "Jobs", kind: "queue" },
    { name: "DB", kind: "db" },
  ],
  steps: [call(0, 1, "http"), call(1, 2, "queue"), call(1, 3, "http")],
} as unknown as Flow;

describe("a map's layout", () => {
  test("no two boxes overlap", () => {
    const { boxes } = layout(map);
    for (const a of boxes)
      for (const b of boxes) if (a !== b) expect(a.x === b.x && a.y === b.y).toBe(false);
  });

  test("it copies as a flowchart with a queue's calls dashed", () => {
    const text = mapMermaid(map);
    expect(text.startsWith("flowchart TD\n")).toBe(true);
    expect(text).toContain("s0 -->|http| s1");
    expect(text).toContain("s1 -.->|queue| s2");
    expect(text).toContain('s3[("DB")]');
  });
});
