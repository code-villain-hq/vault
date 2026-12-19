/**
 * Flows (§33) for the mock harness: a sign-in drawn through five services,
 * with two routes, a branch, a note and one step whose file changed since;
 * none in the empty world.
 */
import type { PaneInfo } from "../lib/types";
import type { Flow, FlowStep } from "../lib/types-flows";

type Args = Record<string, unknown>;

const HOUR = 3_600_000;

function step(
  service: number,
  title: string,
  what: string,
  data: string[],
  file: string,
  line: number,
  more: Partial<FlowStep> = {},
): FlowStep {
  return { service, title, what, data, file, line, routes: [], ms: 5, ...more };
}

function signIn(): Flow {
  const steps: FlowStep[] = [
    step(
      0,
      "Press Sign in",
      "The person presses Sign in on the start page.",
      ["return to"],
      "web/src/auth/SignIn.tsx",
      24,
      { ms: 0 },
    ),
    step(
      1,
      "Start sign-in",
      "The API makes a state and a PKCE verifier, keeps them in a short cookie and sends the browser to the company's account.",
      ["state", "verifier", "return to"],
      "api/src/auth/oidc.rs",
      88,
      { ms: 4 },
    ),
    step(
      2,
      "Sign in at the account",
      "The account asks for a passkey and sends the browser back with a code.",
      ["code", "state"],
      "",
      0,
      { ms: 2400, file: undefined, line: undefined },
    ),
    step(
      1,
      "Check the callback",
      "The API compares the state with the cookie's and trades the code for tokens.",
      ["code", "state", "verifier"],
      "api/src/auth/oidc.rs",
      141,
      {
        ms: 180,
        branch: "State matches → tokens; it doesn't → back to the start page with an error",
      },
    ),
    step(
      0,
      "Show 'try again'",
      "The start page says the sign-in took too long or was started elsewhere.",
      ["error"],
      "web/src/auth/SignIn.tsx",
      61,
      { routes: [1], ms: 2, end: "bad" },
    ),
    step(
      3,
      "Find the person",
      "Looks the person up by the account's subject; SCIM made them earlier.",
      ["subject", "email"],
      "api/src/db/users.rs",
      52,
      { routes: [0], ms: 3 },
    ),
    step(
      4,
      "Write the session",
      "Writes a session row and keeps its id in a cookie for 30 days.",
      ["session id", "user id"],
      "api/src/auth/session.rs",
      31,
      { routes: [0], ms: 6 },
    ),
    step(
      0,
      "Land on the board",
      "The browser follows the return-to address; the board reads the session.",
      ["session id"],
      "web/src/App.tsx",
      40,
      { routes: [0], ms: 90, end: "good" },
    ),
  ];
  return {
    id: "flow-sign-in",
    title: "Signing in",
    question: "How does signing in work?",
    services: [
      { name: "Web app", kind: "web", repo: "web" },
      { name: "API", kind: "service", repo: "api" },
      { name: "Company account", kind: "external" },
      { name: "Users", kind: "db", repo: "api" },
      { name: "Sessions", kind: "db", repo: "api" },
    ],
    steps,
    routes: ["Signed in", "State doesn't match"],
    drawn_at: Date.now() - 3 * HOUR,
    source: "Claude Code",
    notes: [
      {
        id: "n1",
        step: 3,
        text: "The state cookie lives 10 minutes; a slow passkey prompt runs out.",
        at: Date.now() - 2 * HOUR,
        by: "you",
      },
    ],
    stale: [6],
    links: steps.map((s) =>
      s.file
        ? `https://github.com/acme/${s.file.split("/")[0]}/blob/abc123/${s.file.split("/").slice(1).join("/")}#L${s.line}`
        : null,
    ),
  };
}

/** A flow longer than the map, so stepping through it has to scroll. */
function longFlow(): Flow {
  const titles = [
    "Open the hotel page",
    "Ask for rates",
    "Check the session",
    "Look up the hotel",
    "Read cached rooms",
    "Ask the supplier",
    "Map the rooms",
    "Save the rooms",
    "Merge the offers",
    "Price the offers",
    "Sort by price",
    "Send the offers",
    "Fetch offer details",
    "Pick one photo each",
    "Show the room cards",
    "Open a room",
    "Show its photos",
    "Book the room",
  ];
  const lanes = [0, 1, 1, 2, 3, 2, 2, 3, 1, 1, 1, 0, 0, 1, 0, 0, 0, 1];
  const steps = titles.map((t, k) =>
    step(
      lanes[k],
      t,
      `Step ${k + 1} of the room pictures' way to the card.`,
      [`field ${k}`],
      "web/src/hotel.ts",
      10 + k,
    ),
  );
  return {
    id: "flow-long",
    title: "Room pictures to the room card",
    question: "How does the page get room pictures?",
    services: [
      { name: "Web app", kind: "web", repo: "web" },
      { name: "API", kind: "service", repo: "api" },
      { name: "Supplier", kind: "external" },
      { name: "Rooms", kind: "db", repo: "api" },
    ],
    steps,
    routes: [],
    drawn_at: Date.now() - HOUR,
    source: "Claude Code",
    notes: [],
    stale: [],
    links: steps.map(() => null),
  };
}

/** A map of who calls whom (FLOW-14), with a queue and a call back up. */
function backendMap(): Flow {
  const call = (
    from: number,
    to: number,
    via: FlowStep["via"],
    title: string,
    what: string,
    data: string[],
    file: string,
    line: number,
  ): FlowStep => ({ ...step(from, title, what, data, file, line), to, via, ms: undefined });
  const steps = [
    call(
      0,
      1,
      "http",
      "Web → Gateway",
      "Every page's requests go to the gateway.",
      ["API_URL"],
      "web/src/api.ts",
      12,
    ),
    call(
      1,
      2,
      "http",
      "Gateway → Auth",
      "Checks the session on each request.",
      ["AUTH_URL"],
      "gateway/src/routes.rs",
      40,
    ),
    call(
      1,
      3,
      "http",
      "Gateway → Search",
      "Hotel search and rates.",
      ["SEARCH_URL"],
      "gateway/src/routes.rs",
      52,
    ),
    call(
      1,
      4,
      "grpc",
      "Gateway → Booking",
      "Creating and reading bookings.",
      ["BOOKING_ADDR"],
      "gateway/src/booking.rs",
      18,
    ),
    call(
      4,
      5,
      "queue",
      "Booking → booked events",
      "Publishes booking.created.",
      ["KAFKA_BROKERS", "topic booking.created"],
      "booking/src/events.ts",
      30,
    ),
    call(
      5,
      6,
      "queue",
      "booked events → Mailer",
      "Sends the confirmation mail.",
      ["topic booking.created"],
      "mailer/src/consume.ts",
      9,
    ),
    call(
      3,
      7,
      "http",
      "Search → Supplier",
      "Asks the supplier for rooms.",
      ["SUPPLIER_URL", "SUPPLIER_KEY"],
      "search/src/supplier.ts",
      21,
    ),
    call(
      4,
      8,
      "db",
      "Booking → Postgres",
      "Keeps the bookings.",
      ["DATABASE_URL"],
      "booking/src/db.ts",
      5,
    ),
    call(
      3,
      9,
      "cache",
      "Search → Redis",
      "Caches rates for ten minutes.",
      ["REDIS_URL"],
      "search/src/cache.ts",
      14,
    ),
    call(
      6,
      2,
      "http",
      "Mailer → Auth",
      "Looks up the person's address.",
      ["AUTH_URL"],
      "mailer/src/people.ts",
      33,
    ),
  ];
  return {
    id: "flow-map",
    title: "Which backend talks to which",
    question: "Which backend talks to which backend?",
    services: [
      { name: "Web app", kind: "web", repo: "web" },
      { name: "Gateway", kind: "service", repo: "gateway" },
      { name: "Auth", kind: "service", repo: "auth" },
      { name: "Search", kind: "service", repo: "search" },
      { name: "Booking", kind: "service", repo: "booking" },
      { name: "booked events", kind: "queue" },
      { name: "Mailer", kind: "service", repo: "mailer" },
      { name: "Supplier", kind: "external" },
      { name: "Postgres", kind: "db" },
      { name: "Redis", kind: "cache" },
    ],
    steps,
    routes: [],
    drawn_at: Date.now() - 2 * HOUR,
    source: "Claude Code",
    notes: [],
    stale: [6],
    links: steps.map(() => null),
    map: true,
  };
}

export function flowAnswers(seeded: boolean, chatIn: (room: string, args: Args) => PaneInfo) {
  let flows: Flow[] = seeded ? [signIn(), longFlow(), backendMap()] : [];
  let next = 2;
  const find = (a: Args) => {
    const f = flows.find((x) => x.id === a.id);
    if (!f) throw new Error("no such flow");
    return f;
  };
  return {
    flows_list: () => structuredClone(flows).sort((x, y) => y.drawn_at - x.drawn_at),
    flow_delete: (a: Args) => {
      flows = flows.filter((f) => f.id !== a.id);
      return null;
    },
    flow_chat: (a: Args) => {
      const room = () => `flow-${Math.random().toString(16).slice(2, 10).padEnd(8, "0")}`;
      if (!a.id) {
        const r = room();
        // The flow asked for shows at once, empty until the chat draws it (FLOW-9).
        if (a.question) {
          const q = a.question as string;
          flows.push({
            id: `asked-${next++}`,
            title: q,
            question: q,
            services: [],
            steps: [],
            routes: [],
            drawn_at: Date.now(),
            source: "you",
            notes: [],
            stale: [],
            links: [],
            chat: r,
          });
        }
        return chatIn(r, a);
      }
      const f = find(a);
      f.chat ??= room();
      return chatIn(f.chat, a);
    },
    flow_note_add: (a: Args) => {
      const f = find(a);
      f.notes.push({
        id: `n${next++}`,
        step: a.step as number,
        text: a.text as string,
        at: Date.now(),
        by: "you",
      });
      return structuredClone(f);
    },
    flow_note_delete: (a: Args) => {
      const f = find(a);
      f.notes = f.notes.filter((n) => n.id !== a.note);
      return structuredClone(f);
    },
  };
}
