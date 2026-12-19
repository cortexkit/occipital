# phone-reader-steer-stored-v1

A message the person steered into a running turn, and one they queued behind
it, as the apps read them once the runner has stored them. An app that keeps a
pending copy of a sent message ("Adding to this turn") drops it when the stored
row with the same `clientMessageId` arrives; this set shows that row.

Served by Chat Views' real handlers from Model Runner's own recording on the
path a real head takes (`crates/occipital-module/tests/data/broca-steer-stored-v1.2/`,
copied byte for byte, every name synthetic). Agent Coordination owns the head
and starts a turn whose tool call is held. While it runs, Chat Views, a sender
the head's plan names, steers a message into it (`client_message_id`
`client-steer-1`), which that turn answers, and queues one (`client-queue-1`),
which starts its own turn once the first ends.

- `01-page`: the newest page, full view, with `acceptTurnEnds` and
  `acceptTurnSaid`. The turn's system text and first message come from Agent
  Coordination, so they carry `sentBy: {module: "prefrontal"}`. The steer is
  the person's row at ordinal 5, after the held call's result and before the
  answer to it, with `clientMessageId: "client-steer-1"`. The queued message is
  at ordinal 7 with `clientMessageId: "client-queue-1"`. Neither has `sentBy`.
- `02-page-simple`: the same read with `view: "simple"`. The two rows of the
  person keep their ids and ordinals; the module's rows are left out.

A steer's stored row is ordered where the runner put it in the turn, never at
the end of the chat, so an app looks for it by `clientMessageId` across what it
holds, not only among the newest rows. Each request is beside its reply as
`<name>.request.json`; `SHA256SUMS` covers every file but this README.
