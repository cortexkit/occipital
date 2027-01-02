# The chat list

Occipital, which the apps show to people as Chat Views, serves a chat as one list of entries, finished: stored messages, the reply being written, tool calls with their records, notices, and messages that still wait. An app keeps the list by a short rule and draws it. It never joins two sources, compares texts or guesses what belongs together.

The Rust crate [`cortexkit-occipital-chat-list`](../crates/occipital-chat-list) holds the types and the rule. Apps use it directly or through the C interface.

## An entry

An entry is one thing on screen: a passage, a thought, a call, a message, a notice.

| Member | What it is |
|---|---|
| `id` | Given when the entry begins, never changed. A block of a reply is named by its message and its position in it, a person's message by the app's `clientMessageId`, and a message without one by its stored name. When a harness writes several messages into one stored message, each is an entry of its own. |
| `kind` | What it is (`Kind` in the crate). A chat draws nothing for two of them: `closing`, a step that only ended its turn, and `instructions`, what a run was told before its first message. An app keys its views by `id` and `kind`, because a repeated attempt can put another kind under the same `id`. |
| `place` | A word of at most 40 letters, digits and dots. Entries sort by it, byte by byte. It is given once. **A waiting message has none,** and gets one when its runner takes it. |
| `rev` | A number that rises with every change. It counts over the whole chat. |
| `simple` | Whether the apps' Simple view shows the entry. |
| `turn`, `step`, `message` | What the entry belongs to. `message` is the stored name, which search and links use. |
| `state` | How far the entry is, absent when nothing more is expected of it. A message is `waiting`, `refused`, `unknown` (the runner can't say that it arrived) or `withdrawn`; words are `writing` or `stopped` (the unfinished part of an answer the person stopped, which stays until the chat goes on); a call is `writing` (the model is still writing its input, so the content has no `input` yet), `running`, `failed` (it ran and answered with an error) or `unanswered` (it got no answer; the content's `unanswered` says why, such as `cancelled` when the person stopped the turn). |

What decides a row's height comes with the entry's first form: its kind, whether a reply is rich, the size of a picture or video, a call's tool. The one exception is a picture a model writes into its text.

A withdrawn entry is a version like any other: `id`, `rev` and `state: withdrawn`, without content.

A module's notice whose card is still coming has `content.awaitsRecord: true`. Draw it at once as it will stand with its card, so that nothing moves when that arrives. The member goes when the card comes. If none came within about a minute, it becomes `false` and stays: the notice keeps its form, and opening it shows its `text`.

The entry `chat` is the chat's own state: what it is doing or waiting for, how the last run ended, its model, the running call.

`content.keptParts` is how many earlier parts of the chat this computer keeps aside, because messages between them and the chat are missing, for example after a restore from an old backup. It counts the parts of every session the chat had, also before its agent changed its harness. It's missing when there is none and while nobody can say. `session.kept_parts` lists them, oldest first: `{parts: [{part, bytes, kept_since_ms, readable, code?}], can_drop}`. `part` is an opaque name for the three other calls, each with the chat's own `session` and `harness`: `session.kept_part_file` makes one readable file of a part and answers `preparing` until it's `ready`, `session.kept_part_read` reads that file in pieces of at most 131,072 bytes, and `session.kept_part_drop` deletes the part for good. Offer that only when `can_drop` is true, and ask the person once more first. A deletion can be repeated safely.

`content.backup` says that this computer doesn't back the chat's new messages up: `{state, sinceMs, causes?}`. `state` is `elsewhere` (another computer has the chat's backup), `stopped` (the backup was refused, and a person or an update has to change something) or `behind` (the runner goes on trying, but nothing got through for 15 minutes). Treat a value you don't know like these: new messages aren't being backed up. Each of the `causes` has a `code` for the app to word. A `message` in one is for a log. The member comes, changes and goes while the chat is open. When it's missing, there is nothing to say: everything is fine, no backup is switched on, or the chat's runner doesn't report it.

`content.model` is the selection for the next turn. While a change waits, `content.modelChange.running` names the selection still in use, including `variant` and `serviceTier` when supplied. `from` says when the new choice applies (`next_step` or `next_run`), and `sinceMs` says when it was accepted. If the switch failed, `failed` names `atMs` and `causes`. The old model continues and the new choice waits for the next turn. The change disappears once applied, withdrawn or the turn ends.

For a stored reply, use `content.step.model` on its blocks to tell which model wrote it. A missing model is unknown. The chat's current selection cannot tell you who wrote an earlier reply.

### What it holds

- **Text** up to 128 KB, and its `length`. An app reads the rest by the entry's name.
- **A call:** its tool, the data of its line, its sizes and times, and its record. Its output is read when somebody opens it (`session.tool_detail`). A notice that rode its result is an entry of its own behind it.
- **A message:** its files with name, size and dimensions. A message an agent sent with its message tool also carries the quote and the message it answers. When a module changed the person's text before the model got it, as the person had allowed it to, `changedBy` names the modules' ids in their order; the text is the changed one, and what stood there before is kept nowhere.
- **A notice:** the record its module wrote for it.
- **A finished voice call:** the record its module wrote, with the call's length and what was said on it, and in `passedOn` the ids of the entries the call handed the agent. It stands where the call ended.

While a turn is open and no call is running, the `chat` entry can carry `content.lastCall` for the latest tool call known to belong to that turn. It includes the entry id and available `callKey`, `tool`, `schemaPin`, `startedAtMs`, `start` and `record`. This lets a chat opened mid-turn keep showing the last action between steps, even in Simple view. A running call takes precedence. Without a known call in the current turn the field is absent.

## An answer

A read, the opening of a watch and each of its notices have one form:

| Member | What it is |
|---|---|
| `log` | Who counts. `rev` and `place` mean something only under one name. |
| `asOf` | The number this answer stands at. |
| `after` | In a notice: the number of the notice before it. |
| `stretches` | "From this place (`from`) up to that one (`before`) this is everything, in this view." Without `from` it begins at the first message. Without `before` it reaches the end, and covers the waiting messages and `chat` too. `above` says how much of the turn it begins in stands above it. |
| `entries` | Whole entries, or the growth of a text: `{id, rev, onto, at, text}`. |

One notice is one moment: what happens together comes together, so an app draws after a whole notice. A quiet watch still says its number every 20 seconds. The words of a reply that is being written come only while some app has a watch open on the chat; a read alone finds them once the reply is stored. An answer holds at most 256 KB and always at least one entry.

`log` changes when the chat moves to another computer or another harness, when its runner begins a new history, and when Chat Views begins a new list after the runner changed a stored message.

## The calls

| Call | Parameters | Answer |
|---|---|---|
| `session.chat_watch` | `session`, `harness?`, `view?` (`full`, `simple`), `count?`, and `log?` with `after?` to go on from what the app holds | What is newer, if it fits, otherwise the newest entries; then a notice for each change |
| `session.chat_read` | `session`, `harness?`, `view?`, `count?`, and one of `before` or `after` (a place), `around` (an entry's or a message's name), `aroundCall` (a call's key), `ids` (at most 100), or none for the newest | One answer. Names the chat doesn't have come in `neverSeen` |
| `session.chat_read` | `session`, `harness?`, `text` (an entry's name), `from` (a byte) | `{id, from, text, length}` |
| `session.chat_take_back` | `session`, `harness?`, `ids` (at most 100) | `{gone, stays}`: what is off the list and never runs, and why the rest stays |

`count` is 30 when the app names none, and 200 at most.

## The rule

1. For each `id`, keep the version with the highest `rev`, withdrawn ones included.
2. What a stretch covers and doesn't bring is gone, if its `rev` is not above `asOf`.
3. Draw only what lies in a stretch you hold and isn't withdrawn.
4. Sort by `place`. Waiting messages stand below everything, then the app's own unsent ones.
5. A quiet chat still sends a notice every 20 seconds. When nothing has come for 45 seconds, or a notice's `after` isn't the number you hold, open the watch again.
6. Under a new `log`, read around the entry at the top of the screen and change over in one step.

A copy kept on disk is a set of stretches like any other, but its `chat` entry is never drawn.

## When older messages cannot be read

After an update is undone, a runner may be able to read only the newest part of a chat. At the gap, the last page has no `from` cursor. The `chat` entry carries `content.olderUnavailable` with `sealedThrough` (the last inaccessible ordinal) and `cause`. Only `sealed_history_not_requested` calls for a newer version of CortexKit on the computer that hosts the chat. Other causes need a generic explanation, not update advice.

If the entire requested range is inaccessible, the read fails with `provider_unavailable` and the same fields in `detail`. The chat is not empty. When the runner can read across the gap again, the watch ends. Open it again to get the new log and a chat entry without the warning.

## When the runner is away

An open watch stays open. The entry `chat` says `trouble` until the runner is back, with `troubleDetail` naming a runner that isn't running, and messages the person sends meanwhile stand as `waiting`.

A chat that Chat Views doesn't hold can't be opened then. The call is refused `provider_unavailable`, with the detail `{cause: "runner_away", runner}` when the runner isn't running or isn't ready yet, and the app asks again. An app that names its `log` and `after` first gets one answer with the messages that wait or were refused, so its own copy says the truth about them.

## Sending

An app draws its unsent message by the same rule: no place, below everything, under its own id. The served entry with that id takes over. A message that was accepted and then refused stays as an entry with its reason, on every device, until somebody takes it back.
