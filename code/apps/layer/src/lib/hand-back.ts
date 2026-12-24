import type { PaneInfo } from "./types";

/** What an agent said as it stopped (HAND-1). `HandBack` in `hand_back.rs`. */
export interface HandBack {
  /** Names this one, so an answer cannot reach a later question. */
  id: string;
  state: "done" | "waiting" | "decision";
  /** What was done, what it waits for, or the question. */
  text: string;
  background: string | null;
  options: { label: string; detail: string | null }[];
  /** The option it would take, counted from 0. */
  suggested: number | null;
  why: string | null;
  /** The Slack thread it waits for, and why no reply can reach it (SLK-6). */
  slack?: { channel: string; thread: string; problem: string | null } | null;
  at: string;
}

type Said = Pick<PaneInfo, "running" | "activity" | "hand_back">;

/**
 * Waiting for a decision: looked at or not, it is still yours to make, also
 * once its CLI has exited. As `decides` in `hand_back.rs`.
 */
export function decides(p: Said): boolean {
  const stopped = !p.running || p.activity === "done" || p.activity === "idle";
  return stopped && p.hand_back?.state === "decision";
}

/** It said it is done, or that someone else is next: nothing for you to do. */
export function settled(p: Said): boolean {
  return p.hand_back?.state === "done" || p.hand_back?.state === "waiting";
}
