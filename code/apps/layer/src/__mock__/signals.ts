import { emit } from "@tauri-apps/api/event";
import type { PaneInfo, Project, Settings } from "../lib/types";
import type {
  SignalKind,
  SignalProblem,
  SignalSource,
  SignalStack,
  SignalState,
  SignalsView,
  SignalTicket,
} from "../lib/types-signals";

/**
 * Signals (§31) for the mock harness. `?signals=on` connects Grafana and
 * PostHog, gives api a Loki source and web a PostHog one, with problems in
 * every state; `?signals=none` connects them with no source set;
 * `?signals=quiet` has sources and nothing wrong. Without it neither is
 * connected.
 */

const HOUR = 3_600_000;
const RANGES: Record<string, number> = { "1h": HOUR, "24h": 24 * HOUR, "7d": 168 * HOUR };

interface Fixture {
  id: string;
  repo: string;
  environment: string;
  name: string;
  state: SignalState;
  /** Hours ago it was first seen. */
  first: number;
  /** Lines per hour since it started, newest last for the last few hours. */
  rate: (hoursAgo: number) => number;
  release?: string;
  timesUsual?: number;
  lines: string[];
  /** PostHog's: people per hour, and its newest stack. */
  people?: number;
  stack?: SignalStack;
  /** Filed from its Investigate chat (SIG-10). */
  ticket?: string;
}

/** PostHog's projects in the mock (SIG-3). */
export const POSTHOG_PROJECTS = [
  { id: "12345", name: "Acme Web" },
  { id: "12346", name: "Acme Admin" },
];

const frame = (fn: string, file: string, line: number, inApp: boolean) => ({
  function: fn,
  file,
  line,
  inApp,
});

const FIXTURES: Fixture[] = [
  {
    id: "a1",
    repo: "p-api",
    environment: "production",
    name: 'TypeError: Cannot read properties of undefined (reading "…")',
    state: "release",
    first: 0.7,
    rate: () => 40,
    release: "v2.14.0",
    lines: [
      "level=error msg=\"TypeError: Cannot read properties of undefined (reading 'roomId')\" path=/api/bookings/quote",
      "level=error msg=\"TypeError: Cannot read properties of undefined (reading 'roomId')\" path=/api/bookings/quote",
    ],
  },
  {
    id: "a2",
    repo: "p-api",
    environment: "production",
    name: "Timeout calling payment-gateway after <n> s",
    state: "release",
    first: 0.85,
    rate: () => 12,
    release: "v2.14.0",
    // ACME-123 has a task in the mock, so its card offers Open task.
    ticket: "ACME-123",
    lines: ['{"level":"error","msg":"Timeout calling payment-gateway after 30 s","attempt":3}'],
  },
  {
    id: "w1",
    repo: "p-web",
    environment: "production",
    name: "RateLimitError from the hotel supplier API",
    state: "spiking",
    first: 9 * 24,
    rate: (h) => (h < 1 ? 140 : h < 3 ? 40 : 15),
    timesUsual: 9,
    lines: [],
    people: 31,
    stack: {
      kind: "RateLimitError",
      message: "Hotel supplier API answered 429 Too Many Requests",
      frames: [
        frame("fetchJson", "node_modules/ky/distribution/core/Ky.js", 208, false),
        frame("Ky._retry", "node_modules/ky/distribution/core/Ky.js", 161, false),
        frame("searchHotels", "src/lib/supplier.ts", 88, true),
        frame("loadResults", "src/routes/search/+page.ts", 31, true),
        frame("load", "node_modules/@sveltejs/kit/src/runtime/client/client.js", 492, false),
      ],
    },
  },
  {
    id: "a3",
    repo: "p-api",
    environment: "staging",
    name: "panic: runtime error: index out of range [<n>] with length <n>",
    state: "new",
    first: 5,
    rate: (h) => (h % 2 === 0 ? 3 : 0),
    ticket: "ACME-150",
    lines: ["panic: runtime error: index out of range [4] with length 4"],
  },
  {
    id: "w2",
    repo: "p-web",
    environment: "production",
    name: "Unhandled rejection: session expired while refreshing the cart",
    state: "known",
    first: 20 * 24,
    rate: (h) => (h % 5 === 0 ? 2 : 0),
    lines: [],
    people: 2,
    stack: {
      kind: "Error",
      message: "session expired while refreshing the cart",
      frames: [
        frame("refreshCart", "src/lib/cart.ts", 142, true),
        frame("", "src/lib/cart.ts", 120, true),
      ],
    },
  },
  {
    id: "w3",
    repo: "p-web",
    environment: "production",
    name: "Failed to load font <id>.woff2",
    state: "dismissed",
    first: 30 * 24,
    rate: () => 1,
    lines: [],
    people: 1,
  },
];

/** The web repository's problems are PostHog's in the mock; the rest are Loki's. */
const sourceOf = (f: Fixture): SignalKind => (f.repo === "p-web" ? "posthog" : "loki");

export function seedSignals(world: { projects: Project[]; settings: Settings }) {
  const mode = new URLSearchParams(location.search).get("signals");
  if (!mode) return;
  world.settings.grafana_connected = true;
  world.settings.grafana = {
    base_url: "https://acme.grafana.net",
    datasource: "grafanacloud-logs",
  };
  world.settings.posthog_connected = true;
  world.settings.posthog = { host: "https://eu.posthog.com" };
  if (mode === "none") return;
  for (const p of world.projects) {
    if (p.id === "p-api")
      p.signals = [
        { environment: "production", selector: '{app="api", env="production"}' },
        { environment: "staging", selector: '{app="api", env="staging"}' },
      ];
    if (p.id === "p-web")
      p.signals = [{ environment: "production", kind: "posthog", selector: "", project: "12345" }];
  }
}

export function signalAnswers(
  world: { projects: Project[]; settings: Settings },
  chat: (a: Record<string, unknown>) => PaneInfo,
) {
  const mode = new URLSearchParams(location.search).get("signals");
  const dismissed = new Map<string, boolean>();
  const jira = (key: string): SignalTicket => ({
    key,
    url: `https://acme.atlassian.net/browse/${key}`,
  });
  const tickets = new Map<string, SignalTicket>(
    FIXTURES.flatMap((f) => (f.ticket ? [[f.id, jira(f.ticket)] as const] : [])),
  );
  const chats = new Map<string, string>();
  let readAt = Date.now() - 2 * 60_000;
  const name = (id: string) => world.projects.find((p) => p.id === id)?.name ?? id;

  function problem(f: Fixture, range: number, now: number): SignalProblem | null {
    const step = range <= HOUR ? 5 * 60_000 : HOUR;
    const n = range / step;
    const buckets = Array.from({ length: n }, (_, i) => {
      const hoursAgo = ((n - 1 - i) * step) / HOUR;
      if (hoursAgo > f.first) return 0;
      return Math.round(f.rate(Math.floor(hoursAgo)) * (step / HOUR));
    });
    const count = buckets.reduce((a, b) => a + b, 0);
    if (count === 0) return null;
    const firstSeen = now - f.first * HOUR;
    let state = f.state;
    if (dismissed.has(f.id))
      state = dismissed.get(f.id) ? "dismissed" : f.state === "dismissed" ? "known" : f.state;
    if (state === "new" && now - firstSeen > range) state = "known";
    const releaseAt = now - 1.1 * HOUR;
    const source = sourceOf(f);
    return {
      id: f.id,
      source,
      repo: f.repo,
      repoName: name(f.repo),
      environment: f.environment,
      name: f.name,
      state,
      firstSeen,
      lastSeen: now - 60_000,
      count,
      more: false,
      buckets,
      step,
      release: f.release ? { tag: f.release, at: releaseAt } : null,
      lastHour: Math.round(f.rate(0)),
      timesUsual: f.timesUsual ?? null,
      backFromDismissed: false,
      releases:
        f.repo === "p-api" && releaseAt >= now - range ? [{ tag: "v2.14.0", at: releaseAt }] : [],
      lines: f.lines.map((line, i) => ({
        time: now - 60_000 - i * 47_000,
        line,
        labels: { app: name(f.repo), env: f.environment, level: "error" },
      })),
      people: f.people === undefined ? null : Math.min(count, f.people),
      stack: f.stack ?? null,
      link:
        source === "posthog"
          ? `https://eu.posthog.com/project/12345/error-tracking/0193${f.id}`
          : `https://acme.grafana.net/explore?schemaVersion=1&panes=${encodeURIComponent("{}")}`,
      sourceError: null,
      readAt,
      chat: chats.get(f.id) ?? null,
      ticket: tickets.get(f.id) ?? null,
    };
  }

  return {
    signals_view: (a: Record<string, unknown>): SignalsView => {
      const range = RANGES[a.range as string] ?? RANGES["24h"];
      const now = Date.now();
      const sources = world.projects.flatMap((p) =>
        (p.signals ?? []).map((s) => ({
          repo: p.id,
          repoName: p.name,
          environment: s.environment,
          kind: s.kind ?? "loki",
          readAt,
          error: null,
          failures: 0,
          more: false,
        })),
      );
      const live = (f: Fixture) =>
        world.projects
          .find((p) => p.id === f.repo)
          ?.signals?.some((s) => s.environment === f.environment);
      return {
        connected: !!world.settings.grafana_connected || !!world.settings.posthog_connected,
        unset: world.projects.filter((p) => !p.signals?.length).map((p) => p.name),
        sources,
        problems:
          mode === "quiet"
            ? []
            : FIXTURES.filter(live)
                .flatMap((f) => problem(f, range, now) ?? [])
                .sort((x, y) => y.lastSeen - x.lastSeen),
      };
    },
    signals_refresh: () => {
      setTimeout(() => {
        readAt = Date.now();
        void emit("signals:changed");
      }, 700);
      return null;
    },
    // Its agent files a ticket a few seconds in, as a chat's does with jira_create_issue.
    signal_investigate: (a: Record<string, unknown>) => {
      const pane = chat(a);
      const id = a.id as string;
      chats.set(id, pane.cwd);
      setTimeout(() => {
        if (tickets.has(id)) return;
        tickets.set(id, jira("ACME-152"));
        void emit("signals:changed");
      }, 4000);
      return pane;
    },
    signal_dismiss: (a: Record<string, unknown>) => {
      dismissed.set(a.id as string, a.dismissed as boolean);
      return null;
    },
    set_signal_sources: (a: Record<string, unknown>) => {
      const sources = (a.sources as SignalSource[]).filter(
        (s) => s.environment || s.selector || s.project,
      );
      for (const s of sources) {
        if (s.kind === "posthog") {
          if (!POSTHOG_PROJECTS.some((p) => p.id === s.project))
            throw `${s.environment}: choose the PostHog project its errors are in.`;
          if (s.property && !s.value) throw `${s.environment}: give ${s.property} a value.`;
        } else if (!s.selector.trim().startsWith("{"))
          throw `${s.environment}: a stream selector starts with { and names labels, like {app="api"}.`;
      }
      const p = world.projects.find((x) => x.id === a.projectId);
      if (p) p.signals = sources;
      setTimeout(() => void emit("signals:changed"), 300);
      return null;
    },
  };
}
