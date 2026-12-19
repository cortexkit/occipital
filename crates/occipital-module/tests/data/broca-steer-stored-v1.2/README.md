# Stored steer reader samples (v1.2)

Recorded from Model Runner (broca) commit `897703e14978da46b6ee93defc523c053ff712be` through the in-process real store actor,
session loop and serve connection, using the scripted provider and tool plane. The provider's
first answer makes a tool call and the tool is held while the steer and queued control arrive.
Releasing it lets the running turn answer the steer, then lets the queued control start and
finish its own turn. Every project, session, prompt and identifier is synthetic.

## Setup

The session is driven the way an Alfonso head is. Agent Coordination owns it: its route is
attested as `reserved:prefrontal` and stamped with a head scope it owns (`kind: head`,
`ref: synthetic-head`, `scope_epoch: 1`, owner-authorized). Its first send freezes the session
with a plan whose `senders` list holds one entry, Chat Views as Agent Coordination composes it for
a head on Model Runner: `{"module": "occipital", "person": true, "idle_start": true,
"interrupt": true, "succeeds": "thalamus-harness"}`. The plan's one synthetic `work` tool is
admitted by an in-test admitter without fetching any provider. Chat Views sends on its own route,
attested as `reserved:occipital` and carrying no scope stamp, so its sends take Model
Runner's plan-sender path: a string `steer` stands for the ordered list `[steer, idle_start]` and
a string `queue` for `[idle_start]`, and each is recorded as a `DeliveryOrdered` naming
`occipital` before its queued send, which continues under the session's frozen owner.

## Changed since v1.1

In v1.1 Chat Views owned an unscoped session and sent all three messages itself. Here Agent
Coordination (`prefrontal`) owns a scoped session and sends the first message, and Chat
Views (`occipital`) sends the steer and the queued control as a plan-named sender. So:

- the start row's `sender` is `prefrontal` (it was `occipital`), and the start request
  carries the plan instead of a `tools` list;
- the steer and queue replies are pending ordered submissions (`state: pending` with a
  `submission_id`); in v1.1 the steer reply joined the running run (`state: active`);
- in `session.read` the steer row has `delivered_as: {"mode": "steer"}` inside the first run,
  and the queued row has `delivered_as: {"mode": "idle_start"}` as the first row of its own
  run. Both still have `sender: "occipital"` and their `client_message_id`, in
  `session.read` and in display `session.history`;
- `session.head` is read on Agent Coordination's route; the two reads are on Chat Views' route.

The wire field selecting a send's mode is `delivery`; its values here are `steer` and `queue`.

- `00.session.send.start.request.json` / `.reply.json`: Agent Coordination creates the session
  with its plan and starts the held running turn (`send_id` `send-start`, no
  `client_message_id`).
- `01.session.send.steer.request.json` / `.reply.json`: Chat Views steers the running turn.
  `send_id` is `send-steer` and `client_message_id` is `client-steer-1`.
- `02.session.send.queue.request.json` / `.reply.json`: Chat Views queues the control behind that
  turn. `send_id` is `send-queue` and `client_message_id` is `client-queue-1`.
- `03.session.head.request.json` / `.reply.json`: reads the session head after both turns end.
- `04.session.read.request.json` / `.reply.json`: reads the newest 20 messages with
  `include_display_facts: true`, covering all three user rows and their answers.
- `05.session.history.display.request.json` / `.reply.json`: reads display history over the same
  newest-20-message window.

Each request and each reply is a separate compact JSON file containing exactly the bytes sent to
or returned by the serve path. `SHA256SUMS` covers README.md and all twelve JSON files. Re-record
from a checkout with:

```sh
nice -n 10 env CARGO_INCREMENTAL=0 BROCA_RECORD_STEER_STORED_SAMPLES=/path/to/output \
  cargo nextest run --locked -p broca-module-serve --test steer_stored_samples \
  -E 'test(stored_steer_and_queue_reader_samples)'
```
