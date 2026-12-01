import { describe, expect, test } from "bun:test";
import { picksOf } from "../src/components/review/picks";
import { fixedCount, fixParts } from "../src/lib/reviews";
import type { ReviewFinding, ReviewRecord } from "../src/lib/types-review";

function finding(id: string, over: Partial<ReviewFinding> = {}): ReviewFinding {
  return {
    id,
    repo: "api",
    tier: "must_fix",
    category: "bug",
    title: id,
    detail: "",
    file: "a.ts",
    line: 1,
    quote: "",
    requirement: null,
    fix_prompt: "",
    pre_existing: false,
    check: "confirmed",
    check_note: "",
    dismissed: false,
    new: false,
    answer: null,
    disputed_before: null,
    comment: "",
    ...over,
  };
}

const fixedAnswer = {
  answer: "fixed" as const,
  why: "",
  commit: "c91e4f2",
  pane_id: null,
  agent: "Claude Code",
  at_ms: 0,
};

const findings = [
  finding("R1"),
  finding("R2"),
  finding("R3", { tier: "should_fix" }),
  finding("R4", { tier: "could_fix" }),
  finding("R5", { dismissed: true }),
  finding("R6", { answer: fixedAnswer }),
];

describe("picking findings to send together", () => {
  test("untouched, the open must-fix ones are picked", () => {
    expect(picksOf(null, findings).picked).toEqual(["R1", "R2"]);
  });

  test("Pick all takes every confirmed must-fix and worth-a-look, not could-fix", () => {
    expect(picksOf(null, findings).main).toEqual(["R1", "R2", "R3"]);
  });

  test("a dismissed finding or one answered fixed can't be picked", () => {
    const { open, picked } = picksOf(["R4", "R5", "R6"], findings);
    expect(open).toEqual(["R1", "R2", "R3", "R4"]);
    expect(picked).toEqual(["R4"]);
  });

  test("picking none sends none", () => {
    expect(picksOf([], findings).picked).toEqual([]);
  });
});

describe("the Review tab's fixed count", () => {
  const record = { findings, fixed_total: 2 } as unknown as ReviewRecord;

  test("counts what earlier reviews found fixed and what the agent answered fixed", () => {
    expect(fixedCount(record)).toEqual({ fixed: 3, all: 6 });
  });

  test("leaves out dismissed, could-fix and unconfirmed findings", () => {
    const r = {
      findings: [finding("A", { check: "unverified" }), finding("B")],
      fixed_total: 0,
    } as unknown as ReviewRecord;
    expect(fixedCount(r)).toEqual({ fixed: 0, all: 1 });
  });

  test("splits into gone in a later review, fixed by the agent and still to do", () => {
    expect(fixParts(record)).toEqual({ gone: 2, claimed: 1, todo: 3 });
  });

  test("a dismissed finding the agent answered fixed is counted nowhere", () => {
    const r = {
      findings: [finding("A", { answer: fixedAnswer, dismissed: true })],
      fixed_total: 0,
    } as unknown as ReviewRecord;
    expect(fixParts(r)).toEqual({ gone: 0, claimed: 0, todo: 0 });
  });
});
