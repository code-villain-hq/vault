import { describe, expect, test } from "bun:test";
import { follow, type SentFixes } from "../src/components/review/sentFixes";
import type { PaneInfo } from "../src/lib/types";

const SENT_AT = Date.parse("2026-11-29T10:00:00Z");
const sent: SentFixes = {
  paneId: "p",
  name: "Fix login race · api",
  ids: ["R1"],
  at: SENT_AT,
};

function pane(activity: PaneInfo["activity"], since: string, running = true): PaneInfo {
  return {
    id: "p",
    task_id: "t",
    checkout_id: null,
    kind: "agent",
    title: "Claude Code",
    agent_id: "claude",
    cwd: "/tmp",
    running,
    exit_code: null,
    started_at: "",
    last_output_at: "",
    notice: null,
    activity,
    activity_since: since,
    topic: null,
    acp: false,
    spared: null,
  };
}

describe("the line that follows sent fixes (REVW-22)", () => {
  test("an agent that has not started on them yet counts as working", () => {
    expect(follow(sent, pane("idle", "2026-11-29T09:59:00Z"))).toBe("working");
  });
  test("working, asking and answered follow its activity after they arrived", () => {
    expect(follow(sent, pane("working", "2026-11-29T10:00:01Z"))).toBe("working");
    expect(follow(sent, pane("asking", "2026-11-29T10:01:00Z"))).toBe("asking");
    expect(follow(sent, pane("done", "2026-11-29T10:02:00Z"))).toBe("answered");
    expect(follow(sent, pane("idle", "2026-11-29T10:02:00Z"))).toBe("answered");
  });
  test("a closed or ended pane has stopped", () => {
    expect(follow(sent, undefined)).toBe("gone");
    expect(follow(sent, pane("done", "2026-11-29T10:02:00Z", false))).toBe("gone");
  });
});
