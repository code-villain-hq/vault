import { describe, expect, test } from "bun:test";
import { pullRequestCount } from "../src/lib/derive";
import type { CheckoutPr, PullRequest } from "../src/lib/types";

const checkouts = ["a", "b", "c", "d", "e", "f", "g"].map((id) => ({ id }));

function row(checkout_id: string, pr: Partial<PullRequest> | null): CheckoutPr {
  return { checkout_id, pr: pr as PullRequest | null } as CheckoutPr;
}

describe("the number on a task's Pull requests tab", () => {
  test("is nothing for seven repositories with no pull request opened yet", () => {
    const rows = checkouts.map((c) => row(c.id, null));
    expect(pullRequestCount(rows, checkouts)).toBe(0);
  });

  test("counts open and merged pull requests, not closed ones", () => {
    const rows = [
      row("a", { state: "open", merged: false }),
      row("b", { state: "closed", merged: true }),
      row("c", { state: "closed", merged: false }),
      row("d", null),
    ];
    expect(pullRequestCount(rows, checkouts)).toBe(2);
  });

  test("leaves out a repository the task no longer has", () => {
    const rows = [row("gone", { state: "open", merged: false })];
    expect(pullRequestCount(rows, checkouts)).toBe(0);
  });

  test("is nothing before GitHub has answered", () => {
    expect(pullRequestCount(undefined, checkouts)).toBe(0);
  });
});
