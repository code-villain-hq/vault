# Flows

## Purpose

A flow shows how one request moves through a system: which service gets it,
what each one does with it, what data it carries on, and where it can go
wrong. You ask an agent a question ("how does sign-in work?"). The agent
reads the code of the repositories involved and draws the flow. Layer shows
it as a map you can step through, zoom and drag. Nobody keeps a model of
the system by hand. A flow is drawn from the code, it says when the code
has moved on, and one click draws it again.

`docs/features.md` §33 is Layer's contract and names each requirement
(FLOW-1…12). This spec gives the same requirements with their scenarios, so
later changes (`openspec/changes/`) can add to them.

## Requirements

### Requirement: A flow is services and the steps between them (FLOW-1)

A flow MUST have a title, the question it answers, 1 to 10 services and 1
to 60 steps in order. A service has a name and, when it is code you have,
the registered repository it lives in. A step MUST belong to one service and
say what happens there in at most 600 characters. A step MAY name the data
it carries on (at most 12 keys), the file and line where it happens, the
routes it is on, about how long it takes, what decides a branch there, and
whether the request ends there well or badly. A flow MAY name up to 4
routes; the first is the main one.

#### Scenario: A flow that names a service that is not there is refused

- **WHEN** an agent draws a flow with a step on service 4 and only three services
- **THEN** nothing is saved
- **AND** the agent is told which step is wrong and why

#### Scenario: A service outside your code

- **WHEN** a service names no repository (a browser, a payment provider)
- **THEN** the flow is kept, and that service's steps have no code to open

### Requirement: Agents draw flows (FLOW-2)

Agents MUST be able to draw a flow with `draw_flow`, list the flows with
`flows`, and read one with `flow`. `draw_flow` with the id of a flow draws
it again in its place, keeping its notes on steps that keep their title.
Drawing needs no `confirm`: it changes only what Layer shows, and you can
delete a flow in one click. Each chat agent's context says when to draw a
flow and how.

#### Scenario: Asking about the auth flow in Chat

- **WHEN** you ask a chat agent "show me the auth flow"
- **THEN** it reads the code of the repositories involved
- **AND** it calls `draw_flow`
- **AND** Layer says the flow was drawn, with a button that opens it in Flows

### Requirement: A flow says when the code moved on (FLOW-3)

When a flow is drawn, Layer MUST record the commit on the default branch of
each service's repository. When the flow is read, each step that names a
file is marked as possibly out of date if that file changed on the default
branch since. Layer works this out on read, never on a timer. A flow with
such steps says how many, and Redraw asks an agent to draw it again.

#### Scenario: A file a step names changed

- **WHEN** a commit on the default branch changes `src/auth/session.ts`
- **AND** a step of a flow names that file
- **THEN** that step is drawn dashed in the warning colour
- **AND** its panel says the file changed since the flow was drawn

### Requirement: Flows have a view of their own (FLOW-4)

The top bar MUST have **Flows** after Chat. The Flows view MUST list the
flows on the left, newest first, each with its title, how many services and
steps it has, its age and how many steps may be out of date. The
chosen flow fills the rest: the map, and under it the step you are on.

#### Scenario: No flows yet

- **WHEN** there are no flows
- **THEN** the view says what a flow is and offers the question field

### Requirement: The map can be moved like a map (FLOW-5)

The map MUST draw each service as a column and each step as a point in its
service's column, top to bottom in order, joined by curves. The flow uses
the window's whole width: the columns share it, and are never narrower than
128 points, so a flow with many services fits zoomed out. The services'
names stay in a band above the map, each over its column, however the map
is zoomed or moved. Dragging moves
the map, and it keeps sliding a little after you let go. Scrolling moves the
map; pinching, or scrolling with ⌘, zooms around the pointer, between 40%
and 400%. A double-click zooms in there. Buttons zoom in, zoom out, and fit
the whole flow; the zoom is shown as a percentage. The map never moves so far
that the flow leaves the view. When the step you are on leaves the view,
zoomed in or on a flow longer than the map, the map moves to it. Hovering a service lights its column without redrawing the map.

#### Scenario: Dragging while zoomed in

- **WHEN** the map is at 250% and you drag it
- **THEN** it moves with the pointer and stops at the flow's edges

#### Scenario: Playing a long flow at 100%

- **WHEN** a flow is longer than the map and Play reaches a step below it
- **THEN** the map moves down to that step

### Requirement: You step through a flow (FLOW-6)

← and → MUST move to the step before and after, and Play steps on by
itself. Clicking a step goes to it, and a line of ticks under the map shows
where you are. The data moves along the curve from one step to the next as
a small label. Steps done are drawn solid, steps to come dashed, and the
step you are on in the accent colour. When a flow has more than one route,
you choose the route, and only its steps are stepped through.

### Requirement: Each step says what happens there (FLOW-7)

Under the map, the step you are on MUST show its service, its title, what
happens, about how long it takes and the time so far, and the data it
carries: what it added since the step before, and what it dropped. It shows
what decides a branch, whether the request ends there, and the file and
line. Open code opens that line at the repository's host, at the commit the
flow was drawn from, when the host is GitHub. Otherwise the path is copied.

### Requirement: Notes on steps (FLOW-8)

You MUST be able to add a note to a step, of at most 500 characters, and
delete it. Notes are kept with the flow and shown with the step.

### Requirement: Ask for a flow from the view (FLOW-9)

The Flows view MUST have a field to ask for a flow. Asking starts a new
chat with the agent chats start with, telling it to read the code and draw
the flow with `draw_flow`. The question shows at once as a new flow at the
top of the list, opened and marked as being drawn, with that chat on its
right; the chat's `draw_flow` draws it in that flow's place.
Ask about this step and Redraw ask in the flow's own chat (FLOW-13), with
the step's question or the flow's id.

### Requirement: Copy as Mermaid (FLOW-10)

A flow MUST be copyable as a Mermaid sequence diagram, for a pull request,
a ticket or a wiki, where Layer is not.

### Requirement: Where flows are kept (FLOW-11)

Flows MUST be kept on this Mac in `flows.json`, beside `config.json`, at
most 100. Drawing past that is refused, with the advice to delete one.
A file that cannot be read is kept aside, and Layer starts with none.

### Requirement: Deleting a flow (FLOW-12)

You MUST be able to delete a flow from its menu in the list. It asks first.
Its chat is closed and its room removed with it.

### Requirement: Each flow has its own chat (FLOW-13)

Each flow MUST have one chat of its own, on the right of the flow. Its ✕
and the flow's Chat button hide and show it, for every flow at once, and
Layer keeps that and the width it is dragged to across restarts. The chat
runs in a room of its own, `_chat/flow-<8 letters>`, which the flow names
(`chat`), so it is the same chat after a restart; an exited one is resumed
from the panel. Flows' chats are not in the Chat tab, and their banners
open the flow.

#### Scenario: A flow asked for shows before it is drawn

- **GIVEN** a question asked in the view's ask field
- **THEN** a new flow with the question as its title opens at the top of
  the list, marked as being drawn, with its new chat on the right
- **WHEN** that chat calls `draw_flow`
- **THEN** the drawing fills that flow, and no second flow appears

#### Scenario: A question goes to the running chat

- **GIVEN** a flow whose chat is running
- **WHEN** Ask about this step is clicked
- **THEN** the question is typed into that chat, and no second chat starts

### Requirement: Maps of who calls whom (FLOW-14)

A question about the system as a whole MUST be answerable as a map. Agents
draw it with `draw_map`: 2 to 40 services and 1 to 150 calls, each naming
its caller, what it reaches, how (http, grpc, queue, db, cache, file or
other), what wires it up and the file and line where it is set up. A map is
drawn as boxes, callers above what they call, each call an arrow drawn by
its means, and copies as a Mermaid flowchart.

#### Scenario: Asking which backend talks to which

- **GIVEN** the question "Which backend talks to which?" asked in the view
- **WHEN** its chat calls `draw_map`
- **THEN** the asked flow becomes a map, listed as "Map · N services · N
  calls", with a box per service and an arrow per call

#### Scenario: One service's calls

- **GIVEN** an open map
- **WHEN** a service's box is clicked
- **THEN** only the calls to and from it stay lit, until it is clicked again

#### Scenario: A call is opened

- **GIVEN** an open map
- **WHEN** an arrow is clicked
- **THEN** that call opens below the map with what it is for, what wires it
  up, its file, Ask about this call and its notes

#### Scenario: A call that names itself is refused

- **WHEN** `draw_map` gets a call whose caller is what it reaches
- **THEN** nothing is drawn, and the error names that call
