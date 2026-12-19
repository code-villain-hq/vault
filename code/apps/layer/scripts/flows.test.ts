import { describe, expect, test } from "bun:test";
import {
  along,
  clamp,
  contentSize,
  fit,
  follow,
  LANE,
  laneWidth,
  zoomAt,
} from "../src/components/flows/camera";
import { dataDiff, msSoFar, routeSteps, toMermaid } from "../src/lib/flows";
import type { Flow, FlowStep } from "../src/lib/types-flows";

function step(
  service: number,
  title: string,
  data: string[],
  more: Partial<FlowStep> = {},
): FlowStep {
  return { service, title, what: "", data, routes: [], ...more };
}

const flow: Flow = {
  id: "f1",
  title: "Signing in",
  question: "",
  services: [
    { name: "Web", kind: "web" },
    { name: "API: auth", kind: "service" },
  ],
  steps: [
    step(0, "Press Sign in", ["return to"], { ms: 0 }),
    step(1, "Check; the state", ["state", "code"], { ms: 100 }),
    step(0, "Try again", ["error"], { routes: [1], end: "bad", ms: 5 }),
    step(0, "Board", ["session"], { routes: [0], end: "good", ms: 40 }),
  ],
  routes: ["Signed in", "Fails"],
  drawn_at: 0,
  source: "you",
  notes: [],
  stale: [],
  links: [null, null, null, null],
};

describe("a flow's routes", () => {
  test("a step that names no route is on every route", () => {
    expect(routeSteps(flow, 0)).toEqual([0, 1, 3]);
    expect(routeSteps(flow, 1)).toEqual([0, 1, 2]);
  });

  test("the time so far counts the steps of the route up to here", () => {
    expect(msSoFar(flow, [0, 1, 3], 2)).toBe(140);
  });

  test("a step's data is told as kept, added and dropped against the step before", () => {
    const d = dataDiff(step(0, "", ["a", "b"]), step(1, "", ["b", "c"]));
    expect(d).toEqual({ kept: ["b"], added: ["c"], dropped: ["a"] });
  });

  test("the first step's data is all new", () => {
    expect(dataDiff(undefined, step(0, "", ["a"])).added).toEqual(["a"]);
  });
});

describe("a flow as Mermaid", () => {
  test("it is a sequence diagram of the route, without characters Mermaid reads as syntax", () => {
    const text = toMermaid(flow, 0);
    expect(text).toBe(
      [
        "sequenceDiagram",
        "  title Signing in",
        "  participant s0 as Web",
        "  participant s1 as API auth",
        "  s0->>s0: Press Sign in (return to)",
        "  s0->>s1: Check the state (state, code)",
        "  s1->>s0: Board (session)",
        "  Note over s0: ends well",
        "",
      ].join("\n"),
    );
  });
});

describe("the map's camera", () => {
  const view = { w: 700, h: 560 };

  test("zooming keeps the point under the pointer where it is", () => {
    const c = zoomAt({ x: 10, y: 20, k: 1 }, 2, 300, 200);
    expect((300 - c.x) / c.k).toBeCloseTo(290);
    expect((200 - c.y) / c.k).toBeCloseTo(180);
  });

  test("a few services share the whole width, many keep their lane width", () => {
    const lane = laneWidth(6, 1400);
    expect(contentSize(6, 10, 560, lane).w).toBeLessThanOrEqual(1400);
    expect(contentSize(6, 10, 560, lane).w).toBeGreaterThan(1390);
    expect(laneWidth(20, 1400)).toBe(LANE);
  });

  test("zoom stops at 40% and 400%", () => {
    expect(zoomAt({ x: 0, y: 0, k: 1 }, 100, 0, 0).k).toBe(4);
    expect(zoomAt({ x: 0, y: 0, k: 1 }, 0.01, 0, 0).k).toBe(0.4);
  });

  test("the map can't be pulled out of view", () => {
    const content = contentSize(3, 10, 560);
    const c = clamp({ x: -5000, y: 5000, k: 1 }, view, content);
    expect(c.x).toBeGreaterThan(-200);
    expect(c.y).toBeLessThanOrEqual(80);
  });

  test("a wide map fits at less than 100%, a narrow one at 100%, centred", () => {
    expect(fit(view, { w: 1400, h: 560 }).k).toBeCloseTo(0.5);
    const narrow = fit(view, { w: 300, h: 560 });
    expect(narrow).toEqual({ k: 1, x: 200, y: 0 });
  });

  test("the camera moves only to a step out of view", () => {
    const wide = { w: 1000, h: 300 };
    const tall = { w: 300, h: 1200 };
    // The whole map in view: nothing to follow, wherever the step is.
    expect(follow({ x: 0, y: 0, k: 1 }, view, { w: 300, h: 300 }, 5000, 5000)).toBeNull();
    expect(follow({ x: 0, y: 0, k: 2 }, view, wide, 100, 100)).toBeNull();
    expect(follow({ x: 0, y: 0, k: 2 }, view, wide, 600, 100)).toEqual({ k: 2, x: -850, y: 0 });
    // At 100%, a flow taller than the map follows the step down it, not across.
    expect(follow({ x: 0, y: 0, k: 1 }, view, tall, 150, 900)).toEqual({ k: 1, x: 0, y: -620 });
  });

  test("the packet starts and ends on the steps", () => {
    expect(along({ x: 0, y: 0 }, { x: 100, y: 40 }, 0)).toEqual({ x: 0, y: 0 });
    expect(along({ x: 0, y: 0 }, { x: 100, y: 40 }, 1)).toEqual({ x: 100, y: 40 });
  });
});
