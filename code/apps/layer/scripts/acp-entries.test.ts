import { describe, expect, test } from "bun:test";
import { foldRuns, layerSaid, mergeEntries } from "../src/lib/acpEntries";
import type { AcpEntry, AcpToolContent } from "../src/lib/types";

const say = (index: number, text: string, rev = index): AcpEntry => ({
  index,
  rev,
  kind: "agent",
  text,
});
const view = (entries: AcpEntry[], base = 0, reset = false) => ({ entries, base, reset });

describe("a conversation's entries as they change (ACP-7)", () => {
  test("a token streamed into the last reply replaces only that entry", () => {
    const held = [say(0, "hi"), say(1, "Look")];
    const next = mergeEntries(held, view([say(1, "Looking", 5)]));
    expect(next.map((e) => e.index)).toEqual([0, 1]);
    expect(next[0]).toBe(held[0]);
    expect(next[1]).toEqual(say(1, "Looking", 5));
    expect(held[1]).toEqual(say(1, "Look"));
  });

  test("new entries go after, in order, whatever order they came in", () => {
    const next = mergeEntries([say(0, "a")], view([say(2, "c"), say(1, "b")]));
    expect(next.map((e) => e.index)).toEqual([0, 1, 2]);
  });

  test("an entry changed in the middle stays where it was", () => {
    const held = [say(0, "a"), say(1, "b"), say(2, "c")];
    expect(mergeEntries(held, view([say(1, "B", 9)])).map((e) => e.index)).toEqual([0, 1, 2]);
  });

  test("entries below the base are dropped, held or new", () => {
    const held = [say(0, "a"), say(1, "b"), say(2, "c")];
    expect(mergeEntries(held, view([say(1, "B", 9), say(3, "d")], 2)).map((e) => e.index)).toEqual([
      2, 3,
    ]);
  });

  test("a reset replaces everything held", () => {
    const held = [say(0, "a"), say(1, "b")];
    expect(mergeEntries(held, view([say(5, "x")], 5, true)).map((e) => e.index)).toEqual([5]);
  });

  test("nothing changed is the list already held", () => {
    const held = [say(0, "a")];
    expect(mergeEntries(held, view([]))).toBe(held);
  });
});

describe("layerSaid", () => {
  test("a note from Layer folds to its first line, with its tag apart", () => {
    const said = layerSaid(
      "[villain-layer · finished] These finished a turn and wait.\n\n- ACME-1 · Claude Code",
    );
    expect(said).toEqual({
      tag: "finished",
      first: "These finished a turn and wait.",
      rest: "- ACME-1 · Claude Code",
    });
  });

  test("a note with no tag and one line has nothing to unfold", () => {
    expect(layerSaid("[villain-layer] api has just been added")).toEqual({
      tag: "",
      first: "api has just been added",
      rest: "",
    });
  });

  test("the user's own words, even quoting Layer, stay as they are", () => {
    expect(layerSaid("why did [villain-layer · finished] say that?")).toBeNull();
  });
});

const tool = (
  index: number,
  tool: string,
  status = "completed",
  content: AcpToolContent[] = [],
): AcpEntry => ({
  index,
  rev: index,
  kind: "tool",
  id: `t${index}`,
  title: tool,
  tool,
  status,
  content,
  locations: [],
});
const thought = (index: number): AcpEntry => ({ index, rev: index, kind: "thought", text: "…" });
const shape = (entries: AcpEntry[]) =>
  foldRuns(entries).map((i) =>
    i.kind === "run"
      ? `run ${i.entries.map((e) => e.index).join(",")}: ${i.summary}`
      : i.entry.index,
  );

describe("tool calls and thoughts folded into one row (ACP-24)", () => {
  test("a run of commands and thoughts between replies is one row that counts them", () => {
    const entries = [
      say(0, "Looking"),
      tool(1, "execute"),
      thought(2),
      tool(3, "execute"),
      tool(4, "read"),
      thought(5),
      say(6, "Done"),
    ];
    expect(shape(entries)).toEqual([
      0,
      "run 1,2,3,4,5: Ran 2 commands, read 1 file, thought 2 times",
      6,
    ]);
  });

  test("the calls still running at the end stay out, so the step it is on shows", () => {
    const entries = [
      tool(0, "execute"),
      thought(1),
      tool(2, "execute"),
      tool(3, "execute", "in_progress"),
    ];
    expect(shape(entries)).toEqual(["run 0,1,2: Ran 2 commands, thought once", 3]);
  });

  test("a call stuck pending in the middle does not keep the rest out of the fold", () => {
    const entries = [tool(0, "execute", "pending"), tool(1, "execute"), tool(2, "search")];
    expect(shape(entries)).toEqual(["run 0,1,2: Ran 2 commands, searched once"]);
  });

  test("a failed call stands alone and splits the run", () => {
    const entries = [tool(0, "execute"), tool(1, "execute", "failed"), tool(2, "read"), thought(3)];
    expect(shape(entries)).toEqual([0, 1, "run 2,3: Read 1 file, thought once"]);
  });

  test("an edit waiting on a question stands alone", () => {
    const edit = tool(1, "edit", "pending", [{ type: "diff", path: "a.ts", old: null, new: "x" }]);
    expect(shape([tool(0, "read"), edit, thought(2)])).toEqual([0, 1, 2]);
  });

  test("one call, or thoughts alone, are not folded", () => {
    expect(shape([tool(0, "execute"), say(1, "ok"), thought(2), thought(3)])).toEqual([0, 1, 2, 3]);
  });

  test("kinds it has no word for are counted as tools", () => {
    expect(shape([tool(0, "other"), tool(1, "switch_mode")])).toEqual(["run 0,1: Used 2 tools"]);
  });
});
