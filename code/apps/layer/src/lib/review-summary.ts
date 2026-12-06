import type { ReviewRecord, SummaryPart } from "./types-review";

/**
 * What the Review tab shows of what the branch does (REVW-26): the record's
 * parts, or, for a review from before them, its summary's `repo: …` lines
 * as parts with no points. Run together as one paragraph, three
 * repositories' sentences were a wall nobody read.
 */
export function summaryParts(
  record: Pick<ReviewRecord, "summary" | "parts"> | null | undefined,
): SummaryPart[] {
  if (!record) return [];
  if (record.parts.length) return record.parts;
  const lines = record.summary
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);
  return lines.map((line) => {
    const named = lines.length > 1 ? /^([\w.-]+): (.+)$/.exec(line) : null;
    return named
      ? { repo: named[1], did: named[2], points: [], unrelated: null, diagram: null }
      : { repo: null, did: line, points: [], unrelated: null, diagram: null };
  });
}
