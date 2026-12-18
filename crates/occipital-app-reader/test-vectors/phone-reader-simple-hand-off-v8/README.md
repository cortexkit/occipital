# phone-reader-simple-hand-off-v8

This set replaces `phone-reader-simple-hand-off-v7`, which stays frozen with the versions before it. Simple pages now name Simple rule 5 (`:simple:5`). The Simple view now shows every text part with words of a reply whose method is `text`, wherever it sits in its turn, and, with no method recorded, every text part with words of the reply that ends a turn with no `say` message in it. Rule 4 showed only the last text of a turn's last reply. This set's rows read the same under the new rule, so only the Simple versions, and the `heldCopy` names that digest them, change.

What v7 said, still true:

This set replaces `phone-reader-simple-hand-off-v5`. The tool catalog changed
in place again: `Fact` gained an optional `detail` (an id or a code drawn
beside its value), and a row's `ToolHeader` may now sit alone in a `Slot` so
it can read the record. So its digest is now
`sha256:91c70fc8da7937f8c1acfa4d7b41c0ac4a716fde3a224d14124b65bcaaedc0e1`, and
v5's (`sha256:ec7d5336…`) is no longer accepted. Only the digests change, in
`04-notice-view` and the template reads `05` and `06`. Every other file is
v5's bytes.

What a voice call hands the agent, as the Simple view and the full view show
it.

v2 superseded `phone-reader-simple-hand-off-v1`, which stays frozen.
v2 changed only `02-full-page.json`: the hand-offs' full rows carry
`handOff: true` too, so an app drawing the full view tells a hand-off from
any other module's message. Served through
Occipital's real request handling by `occipital-module`'s
`broca::tests::simple_samples`, so each reply is byte for byte what a phone
receives. `NN-name.request.json` is the request the app sends and
`NN-name.json` the reply body. `SHA256SUMS` lists every file but this README.
`phone-reader-simple-v4` holds every other Simple view case.

During a call, the module that runs it (the voice front) sends the agent what
the person said, inside its own framing: a hand-off. Before it sends, it
writes a notice record for the hand-off holding only the person's words from
the call. The agent answers with `say`.

The chat is invented, a Broca head whose plan gives the agent `say`:

| Ordinal | Message | In the Simple view |
| --- | --- | --- |
| 1 | the person types "Morning." | yes |
| 2, 4, 9 | the agent's prose | no |
| 3 | a hand-off, with its record | yes, `handOff: true` |
| 5 | the agent's `say` answer | yes |
| 6 | the `say` call's result | no |
| 7 | a second hand-off, whose record never arrived | yes, `handOff: true` |
| 8 | a message from a module that doesn't run calls | no |

## Files

- `01-simple-page.json`: the Simple view. Each hand-off keeps its text parts
  as served and carries `sentBy` with the voice front, plus `handOff: true`.
- `02-full-page.json`: the full view. Each hand-off keeps every part and
  carries `sentBy` and `handOff: true`. The other module's message carries
  only `sentBy`.
- `03-hand-off-records.json`: `session.wake_records` with
  `acceptNoticeRecords: true` for both hand-offs. The first has its record
  under `notices`. The second has none.
- `04-notice-view.json`: the voice front's notice view,
  `nv1:colliculus:hand_off:1`, whose data is `{said}`.
- `05-template-row.json`, `06-template-page.json`: that view's row and page
  templates, which this set invents. The voice front serves its own.

## How to draw a hand-off

A row with `handOff: true` is a line from the call, never the person's own
message. Its text is the voice front's framing for the agent, so don't draw it.

- When the row has a record, draw the person's words from the record's
  `data.said`, such as "You said on the call: «Is the release ready to
  tag?»".
- Without one, draw a quiet "From your call" line with no words.

A view that shows everything the agent was sent, such as a transcript, may
still show the row's text as the voice front's message.

The agent's `say` answer follows it as an ordinary message.
