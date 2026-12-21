# phone-reader-simple-v9

This set replaces `phone-reader-simple-v8`, which stays frozen with the versions before it. A `say` call that hasn't been answered yet is now in the view as a `message` part marked `pending: true`, holding only its text: a runner stores a step once the model has written it, often before its calls run, and the live view has shown the message since its first words. So `05-claim-diverged-say-answered` changes: the pending message was already in the view when the claimant last read, so the window holds six rows to still reach `m1707`, and its answer changes the row in place (`pending` goes, `level` joins). Every other file is byte-identical to v8's.

What v8 said, still true:

This set replaces `phone-reader-simple-v7`, which stays frozen with the versions before it. Simple pages now name Simple rule 5 (`:simple:5`). The Simple view now shows every text part with words of a reply whose method is `text`, wherever it sits in its turn, and, with no method recorded, every text part with words of the reply that ends a turn with no `say` message in it. Rule 4 showed only the last text of a turn's last reply. This set's rows read the same under the new rule, so only the Simple versions, and the `heldCopy` names that digest them, change.

What v7 said, still true:

This set replaces `phone-reader-simple-v6`, which stays frozen. Only `12-no-message-tool` changes. Its chat is history with no run ids that ends on the agent's reply "Working on it." while no run is going. Nothing can join that turn now, so Chat Views counts it as ended, and since the turn sent no `say` message, its final plain text is its answer and joins the view. v6 left it out until a next message arrived. Every other file is byte-identical to v6's.

This set supersedes `phone-reader-simple-v4`, which stays frozen. A chat's first newest page now reads only the newest 400 messages, and an older page reads at most 1,200, so a busy chat opens quickly in the Simple view: the app pages back for more while its screen isn't full. The chat has 1,700 messages of the agent's prose (v4 had 1,300), so an older page still stops without reaching the start. The rows, versions and claims are unchanged.

The Simple view of a busy chat, as an app reads it with `view: "simple"` on
`session.transcript_page` and `session.transcript_watch`. Reads without it are
unchanged.

## The rule, version 2

A row is in the view when it is one of these:

1. **The person's message:** role `user`, with none of `notice`, `speaksFor`,
   `sentBy` and `origin`, that still has words, a file or an `unreadable` part
   once balanced `<tag …>…</tag>` spans a host put in are taken out. A text
   block that starts with such a span is served `injected` whole, so the words
   after it count. A part the host wrote (`host: true`) never does.
2. **The agent's `say` message:** an assistant row with a `message` part.
3. **The agent's ask:** an assistant row with an `ask` call whose input files
   an ask (`action` absent or `create`).
4. **The person's answer to an ask:** a wake (`notice`) whose wake record holds
   an `ask_answer` item.
5. **The agent's plain words:** every text part with words of a reply whose
   method is `text`, wherever it sits in its turn, or, with no method
   recorded, of the reply that ends a turn with no `say` message in it.
   This chat's replies record `say`, so none shows here;
   `phone-reader-reply-method-v1` shows them.

## Rows

Ordinals and message ids are the full history's, so a message is the same in
either copy. Each row has only what the view draws:

- **person:** its parts, without the host's and without `injected` parts that
  are only a host's block; `text` and `files` as served;
- **agent:** only its `message` parts and its `ask` calls that file an ask,
  each whole (`callId`, `callKey`, `partKey`, input, times); `text` is `""` and
  `blockSummaries` and `files` are empty;
- **answer to an ask:** no parts and `text` `""`; draw it from
  `session.wake_records`.

An ask's id is in prefrontal's record for the call (`askId`), read with
`session.tool_records` by the call's `callKey`.

## Versions, paging and claims

- Every reply says `view: "simple"`. Its `version` is the full one with
  `:simple:5` added, so a full claim never matches a Simple read, and a new
  rule reloads only the Simple copies.
- A read goes back through the history until it holds `limit` rows, reaches
  the start, or has read its bound of messages: 400 for a chat's first newest
  page, 1,200 for an older page. Later newest pages serve the rows already
  found, however few, plus anything new. So a page can hold fewer rows than
  `limit`, or none, without being at the start: page back while the screen
  isn't full.
  `nextBeforeOrdinal` is where the read stopped; go on from it with
  `beforeOrdinal`. Every page that isn't at the start has one.
- A newest page with no rows at the start says `emptyReason`: `empty` for a
  chat with no messages, `nothing_visible` when none of them is in the view.
- A claim names the Simple version it holds. It is checked against the Simple
  copy its claimant was served, so a row that changed or newly joins the view
  inside the held range answers `diverged`, with a resync from that row.
- A read of one message by position (`messageOrdinal`, `aroundMessageId`,
  `afterOrdinal`) reads the full stream; with `view` it is refused.
- On a chat whose agent has no message tool, `say` calls are tool calls, so
  the view holds only the person's rows, the asks and the answers. Read the
  full stream there.

## Files

The chat: the person's question (`m1`), 1,700 messages of the agent's prose,
then a wake (`m1702`), a person's message that is only a host's block
(`m1703`), one that mixes a block with words (`m1704`), a host-only row
(`m1705`), a photo (`m1706`), a reply with prose, a `say`, an ask it files and
an ask it dismisses (`m1707`, results in `m1708`), a second ask (`m1709`, its
result in `m1710`), a wake holding the person's answer to it (`m1711`), and
more prose.

- `01-newest-page`: `m1704`, `m1706`, `m1707`, `m1709` and `m1711`, each as
  drawn. `m1707` keeps its `say` and the ask it files, not the dismissal.
- `02-older-past-the-bound`: no rows, not at the start, and where to go on.
- `03-older-to-the-start`: `m1`, at the start.
- `04-claim-matched`: after more prose and a new message from the person, only
  the message is new.
- `05-claim-diverged-say-answered`: a `say` that was pending when the
  claimant last read is answered: its row changes in place inside the held
  range, so the claim answers `diverged` from it.
- `06-claim-diverged-late-record`: prefrontal's record for `m1707`'s `say`
  arrives after the claimant read it; the row comes back with its `replyTo`.
- `07-claim-outside-window`: a claim on the oldest message, with
  `acceptClaims: ["outside_window"]`.
- `08-full-claim-on-the-view`: a full version claimed with `view`:
  `cursor_expired`.
- `09-claim-after-rewrite`: the history is rewritten: `cursor_expired` with
  the new version.
- `10-exact-read-refused`: `messageOrdinal` with `view`, refused.
- `11-nothing-visible`: a chat of the agent's prose only.
- `12-no-message-tool`: the same chat on an agent without `say`; the answer
  the history ends on (`m1712`) shows, since the chat is idle.
- `13-ask-records`: the asks' ids from prefrontal's records.

These replies come from Occipital's real handlers, fed these runner entries,
the plan, prefrontal's wake and message records, and its ask records. Each
`.json` file is the response body and each `.request.json` file is the request.
`SHA256SUMS` covers every file but this README.
