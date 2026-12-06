import { memo, useState } from "react";
import { standsAlone, type AcpItem } from "../lib/acpEntries";
import type { AcpEntry, AcpToolContent } from "../lib/types";

/* oxlint-disable react/no-array-index-key -- what an agent sent, in order: tool output has no ids */

/** What the agent thought, folded. */
export function Thought({ text }: { text: string }) {
  return (
    <details className="acp-thought">
      <summary>Thinking</summary>
      <div>{text}</div>
    </details>
  );
}

/**
 * Tool calls and thoughts that followed one another, as one row that counts
 * them (ACP-24). What it holds is drawn once it is first opened, as a tool
 * call's output is. Redrawn only when one of its entries changed.
 */
export const ToolRun = memo(
  function ToolRun({ run }: { run: Extract<AcpItem, { kind: "run" }> }) {
    const [opened, setOpened] = useState(false);
    return (
      <details
        className="acp-run"
        onToggle={(e) => {
          if (e.currentTarget.open) setOpened(true);
        }}
      >
        <summary className="acp-tool-head">
          <span className={`mark ${run.working ? "in_progress" : "completed"}`}>
            {run.working ? STATUS_MARK.in_progress : STATUS_MARK.completed}
          </span>
          <span className="acp-run-summary">{run.summary}</span>
        </summary>
        {opened && (
          <div className="acp-run-entries">
            {run.entries.map((e) =>
              e.kind === "tool" ? (
                <Tool key={e.index} entry={e} />
              ) : e.kind === "thought" ? (
                <Thought key={e.index} text={e.text} />
              ) : null,
            )}
          </div>
        )}
      </details>
    );
  },
  (a, b) =>
    a.run.summary === b.run.summary &&
    a.run.working === b.run.working &&
    a.run.entries.length === b.run.entries.length &&
    a.run.entries.every((e, i) => e === b.run.entries[i]),
);

const STATUS_MARK: Record<string, string> = {
  pending: "○",
  in_progress: "◐",
  completed: "✓",
  failed: "✗",
};

export function Tool({ entry }: { entry: Extract<AcpEntry, { kind: "tool" }> }) {
  // Its output is drawn once it is first opened, not before. A long
  // conversation holds hundreds of closed tool calls, each with up to 64KB
  // of output, and every one of them was in the page, diffs worked out,
  // whether or not anyone ever looked.
  const [opened, setOpened] = useState(false);
  const detail = entry.content.length > 0 || entry.locations.length > 0;
  const head = (
    <>
      <span className={`mark ${entry.status}`}>{STATUS_MARK[entry.status] ?? "○"}</span>
      <span className="acp-tool-title">{entry.title}</span>
      {/* OpenCode's title is often only its kind: "execute" beside "execute" (ACP-24). */}
      {entry.tool !== "other" && entry.tool !== entry.title && (
        <span className="acp-tag">{entry.tool}</span>
      )}
    </>
  );
  if (!detail)
    return (
      <div className="acp-tool">
        <div className="acp-tool-head">{head}</div>
      </div>
    );
  // Open while an edit waits, so a question about it is answered seeing what
  // it would write; and when it failed, to show why.
  const open = standsAlone(entry);
  return (
    <details
      className="acp-tool"
      open={open || undefined}
      onToggle={(e) => {
        if (e.currentTarget.open) setOpened(true);
      }}
    >
      <summary className="acp-tool-head">{head}</summary>
      {(open || opened) && (
        <>
          {entry.locations.length > 0 && (
            <div className="acp-locations mono">{entry.locations.join("\n")}</div>
          )}
          {entry.content.map((c, i) => (
            <ToolOutput key={i} content={c} />
          ))}
        </>
      )}
    </details>
  );
}

function ToolOutput({ content }: { content: AcpToolContent }) {
  if (content.type === "text") return <pre className="acp-output">{content.text}</pre>;
  return (
    <div className="acp-diff">
      <div className="acp-diff-path mono">
        {content.path}
        {content.old === null ? " (new)" : ""}
      </div>
      <pre>
        {changedLines(content.old ?? "", content.new).map((l, i) => (
          <div key={i} className={l.mark === "+" ? "add" : l.mark === "-" ? "del" : "ctx"}>
            {l.mark} {l.text}
          </div>
        ))}
      </pre>
    </div>
  );
}

/**
 * The lines that changed, with up to three either side: the shared start and
 * end are cut down, and the middle shown as removed then added. Enough to
 * judge an edit by, which is what a permission question needs; the Diff tab
 * has the real thing.
 */
function changedLines(old: string, now: string): { mark: string; text: string }[] {
  const a = old === "" ? [] : old.split("\n");
  const b = now.split("\n");
  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;
  let end = 0;
  while (
    end < a.length - start &&
    end < b.length - start &&
    a[a.length - 1 - end] === b[b.length - 1 - end]
  )
    end++;
  const context = 3;
  const out: { mark: string; text: string }[] = [];
  for (const l of a.slice(Math.max(0, start - context), start)) out.push({ mark: " ", text: l });
  for (const l of a.slice(start, a.length - end)) out.push({ mark: "-", text: l });
  for (const l of b.slice(start, b.length - end)) out.push({ mark: "+", text: l });
  for (const l of b.slice(b.length - end, Math.min(b.length, b.length - end + context)))
    out.push({ mark: " ", text: l });
  return out;
}
