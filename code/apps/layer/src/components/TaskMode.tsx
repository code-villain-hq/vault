import { modeNeedsYou } from "../lib/modes";
import { useTaskMode } from "../lib/panes";

/** What a task needs, in words (HAND-3), on a line of its row; in full on hover. */
export function TaskMode({ taskId }: { taskId: string }) {
  const mode = useTaskMode(taskId);
  if (!mode) return null;
  return (
    <div
      className={`ws-mode${modeNeedsYou(mode.kind) ? " needs-you" : ""}`}
      title={mode.text ? `${mode.word} ${mode.text}` : undefined}
    >
      <span className="mode-word">{mode.word}</span> {mode.text}
    </div>
  );
}
