/** Ask what's next (HAND-7): one agent asked every other second. */
import { emit } from "@tauri-apps/api/event";

export function askAllAnswers() {
  const s = { open: 3, closed: 9, running: false, left: 0, why: null as string | null };
  let timer = 0;
  const step = () => {
    s.left -= 1;
    s.why = s.left % 3 === 0 ? "waiting for those already open" : null;
    if (s.left <= 0) {
      clearInterval(timer);
      Object.assign(s, { running: false, left: 0, why: null });
    }
    void emit("ask-all", { ...s });
  };
  return {
    ask_all_status: () => ({ ...s }),
    ask_all: () => {
      Object.assign(s, { running: true, left: s.open + s.closed, open: 0, closed: 0 });
      timer = window.setInterval(step, 2000);
      return { ...s };
    },
    ask_all_stop: () => {
      clearInterval(timer);
      Object.assign(s, { running: false, closed: s.left, left: 0, why: null });
      return { ...s };
    },
  };
}
