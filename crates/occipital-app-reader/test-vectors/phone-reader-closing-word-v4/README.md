# phone-reader-closing-word-v4

This set replaces `phone-reader-closing-word-v3`, which stays frozen with the versions before it. Simple pages now name Simple rule 5 (`:simple:5`). The Simple view now shows every text part with words of a reply whose method is `text`, wherever it sits in its turn, and, with no method recorded, every text part with words of the reply that ends a turn with no `say` message in it. Rule 4 showed only the last text of a turn's last reply. This set's rows read the same under the new rule, so only the Simple versions, and the `heldCopy` names that digest them, change.

What v3 said, still true:

This set replaces `phone-reader-closing-word-v2`, which stays frozen with v1. Its cases are v2's. Each ordered watch notice and ordered read now also names its live view's `mode` (`"ordered"`) beside its `ring`, as `phone-reader-ordered-v8` explains.

What v2 said, still true:

This set replaces `phone-reader-closing-word-v1`, which stays frozen. Each reply now records the method `say`, as a runner declaring `reply_method` serves it (runner contract §9.28), so rows carry `replyMethod: "say"`. Chat Views draws a `say` call as a message by that, no longer by the plan in force. The closing lines are left out as before.

A chat whose agent talks to the person through prefrontal's `say`, read by an
app. The agent's plan names `sent` as the word that only ends a turn (runner
contract §9.27, `turn_end_word`): the word the agent ends a turn with once it
has said everything through `say`. Chat Views leaves each reply's **closing
line** out of what it serves, on pages and live, so the apps draw what they
receive and match no words themselves. It replaces
`phone-reader-turn-end-v1`, whose `endsTurn` mark Chat Views no longer sends.

A closing line is the last line of a reply's last drawn part (past reasoning
and blank text), when that part is text and no call or `say` message follows
it in the message. Trimmed, it is the plan's word in any letter case,
optionally after a message number (`§41§`) and optionally followed by one
period. A line that holds the word among other words is ordinary text, and a
`say` message is never cut.

**Saved replies.** The part loses its closing line and the blank text around
it, and is marked `closingRemoved: true`. Its text is what came before the
line, and empty when the part was only the line. The row's `text` is cut the
same way. A reply that came back empty has no parts and no mark, so an app can
tell it from one that only ended its turn. The runner's stored text and the
model's history keep the line.

**Live replies.** A trailing line that could still become a closing line is
held back from every display feed, and from a baseline, until the next words
rule it out or a call or another non-reasoning block of the message starts.
Then it goes out as ordinary words. A line still held when its message is
stored never goes out: the stored row, which doesn't have it, replaces the live
words.

**Nothing changes** while the plan names no word. A chat whose rows change this
way, such as when its plan starts naming a word, keeps its page version. An
app's claim on the newest rows it holds is answered `diverged`, which sends
those rows again from the first one that changed. An older page an app cached
keeps its old text until the app reads it again.

The chat before the run:

| Message | What it holds | Served |
| --- | --- | --- |
| `m2` | A `say` message | unchanged |
| `m4` | Reasoning, then the text ` Sent.` with a line break | part 1 empty, marked |
| `m6` | "I sent it to the team." | unchanged: the word among other words |
| `m7` | The text `sent`, then a `read` call | unchanged: the reply goes on |
| `m9` | A `say` message whose text is `sent` | unchanged: a message |
| `m11` | "The notes are read.", a blank line, then `§41§ sent` | "The notes are read.", marked |
| `m12` | Nothing | no parts, no mark |

The live run, on a runner that announces each message's blocks:

| Message | What streams | Shown live |
| --- | --- | --- |
| `m13` | Reasoning, then "The gate is green." and a line break, `Se`, `nt.`; then stored | The reasoning and "The gate is green." with its line break |
| `m14` | `Se`, then `nding the logs now.` | "Sending the logs now.", once the second piece rules the line out |
| `m15` | `sent`, then a `read` call's block | `sent`, when the call's block is announced, before it |

| File | What the app receives |
| --- | --- |
| `01-page-with-word.json` | The newest page while the plan names `sent` |
| `02-simple-page-with-word.json` | The same, in the Simple view (`view: "simple"`), which draws none of those replies |
| `03-page-without-word.json` | The same chat while the plan names no word: every reply whole, nothing marked |
| `04-plain-01-session.display_watch.request.json` | A display watch with `acceptToolFrames` and `acceptMessageFrames` |
| `04-plain-02` to `-07-watch-notice.json` | Its notices through the run |
| `05-ordered-01-session.display_watch.request.json` | A display watch with `acceptOrderedFrames` too |
| `05-ordered-02` to `-07-watch-notice.json` | Its notices through the run |
| `06-plain-baseline-holding.json` | A plain display read without a cursor while `m13` holds `Se`: its frame has the words before it |
| `07-ordered-baseline-holding.json` | An ordered display read without a cursor at the same moment: block 1's text has the words before it |
| `08-page-after-the-run.json` | The newest page once the run is stored: `m13` without its closing line, `m14` whole, `m15`'s word before its call |

Each `NN-*.request.json` beside a file is the request that produced it. A
ring identity reads as `@RING@` and a tool frame's `asOfMs` is fixed, so the
bytes don't change from run to run. The chat is made up. `SHA256SUMS` lists
every file but this README. Checked by
`occipital-module/src/app_reader/broca/tests/closing_word_samples.rs`.
