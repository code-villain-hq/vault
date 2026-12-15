import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef } from "react";
import { useStore } from "../store";
import type { TaskPrs } from "./types";

/** How often your tickets are re-read while the window can be seen (TKT-7). */
const TICKETS_EVERY_MS = 180_000;

/**
 * Your tickets, read unless they were within `within` ms, and kept fresh
 * every three minutes while the window can be seen, in front or not: on a
 * second screen it is still looked at. While it is hidden the backend looks
 * for itself, for the banners: a hidden webview's timers are the ones macOS
 * throttles or stops.
 *
 * The timer skips itself while the window is away, so without a read on
 * return a return could show a list up to three minutes old, and the next
 * tick came at no predictable time (TKT-7).
 */
export function useIssueReads(): (within: number) => void {
  const readAt = useRef(0);
  const read = useCallback((within: number) => {
    const s = useStore.getState();
    if (s.settings?.tracker == null || Date.now() - readAt.current < within) return;
    readAt.current = Date.now();
    void s.refreshIssues({ quiet: true });
  }, []);
  useEffect(() => {
    // guard: allow poll — Jira cannot push to a desktop app, and this skips itself while hidden.
    const t = setInterval(() => {
      if (document.visibilityState === "visible") read(TICKETS_EVERY_MS - 5_000);
    }, TICKETS_EVERY_MS);
    return () => clearInterval(t);
  }, [read]);
  return read;
}

/**
 * What the backend swept while the window was not in front (PR-8): rows and
 * the tickets it moved, taken as the window's own sweep is.
 */
export function usePrSweeps() {
  useEffect(() => {
    const p = listen<TaskPrs[]>("prs:swept", (e) => useStore.getState().applyPrSweep(e.payload));
    return () => {
      void p.then((un) => un());
    };
  }, []);
}
