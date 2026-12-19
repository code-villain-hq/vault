# Share flows with the workspace

## Why

Flows (`openspec/specs/flows/spec.md`) are kept on one Mac. A flow one
person asked for is useful to the whole team, like a repo note (MEM-7).

## What changes

- A `Flow` record in Layer's server (`crates/domain`, a migration, rules in
  `crates/sync`), keyed by the repositories it passes through by their
  remote key, the way notes are.
- `flows.rs` queues each change for the workspace through
  `config/shared.rs`, and takes what the workspace sends, as `notes.rs`
  does.
- A guest sees a flow only when it is in their repositories (PROF-20).
- FLOW-11 changes: flows are kept in the workspace, with this Mac's copy in
  `flows.json`.

## Later, not in this change

- Review shows the flows a branch passes through, and marks the steps it
  changes.
- A task's context file lists the flows of its repositories.
- Paths a step reads from logs or traces (Signals), shown as real timings.
