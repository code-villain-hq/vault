/** Flows (§33), as `flows.rs` and `commands/flows.rs` send them. */

export type ServiceKind =
  | "user"
  | "web"
  | "app"
  | "service"
  | "db"
  | "queue"
  | "cache"
  | "external";

export interface FlowService {
  name: string;
  kind: ServiceKind;
  repo?: string;
  repo_key?: string;
  commit?: string;
}

export interface FlowStep {
  service: number;
  title: string;
  what: string;
  data: string[];
  file?: string;
  line?: number;
  /** Route indexes; empty means every route. */
  routes: number[];
  ms?: number;
  branch?: string;
  end?: "good" | "bad";
  /** In a map (FLOW-14): the service this call reaches. */
  to?: number;
  /** In a map: how it reaches it. */
  via?: Via;
}

export type Via = "http" | "grpc" | "queue" | "db" | "cache" | "file" | "other";

export interface FlowNote {
  id: string;
  step: number;
  text: string;
  at: number;
  by: string;
}

export interface Flow {
  id: string;
  title: string;
  question: string;
  services: FlowService[];
  steps: FlowStep[];
  routes: string[];
  drawn_at: number;
  source: string;
  notes: FlowNote[];
  /** A map of who calls whom (FLOW-14): its steps are calls, in no order. */
  map?: boolean;
  /** Steps whose file changed since it was drawn (FLOW-3). */
  stale: number[];
  /** Each step's line on GitHub, or null (FLOW-7). */
  links: (string | null)[];
  /** Its own chat's room under `_chat` (FLOW-13), once it has one. */
  chat?: string;
}
