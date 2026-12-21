# phone-reader-say-pending-v1

One Model Runner turn as an app receives it on its two watches, in the order
it receives them: a step that sends a `say` message beside four other calls
that end out of order, then a step whose `say` fails. Every file is served
through Chat Views' real request handling from a fake Model Runner, so each is
byte for byte what an app gets. All text is synthetic.

The first step has the shape of a real one (21 Dec 2026, 20:43:55Z), with
Model Runner's timings, in milliseconds from the run's start:

| At | What happens |
| --- | --- |
| live | The model writes `Checking.` and the message (`call_say`). |
| 55,446 | The step is stored (`m3`), before its calls run. |
| 55,454 | The five calls start. |
| 55,482, 55,488, 55,564, 57,601 | `board`, `ask`, the message and the quick `bash` end. |
| 75,989 | The slow `bash` ends. Model Runner stores the step's five results together, as one row (`m4`). |

So for 20 s the stored copy holds a step whose calls have no results, though
the live view saw most of them end. Chat Views draws the stored `say` call as
a `message` part from the moment the step is stored, marked `pending: true`,
with only its text, at the call's place, under the `callId` and `callKey` its
live frames used. Its result removes `pending` and adds `level`, in place.
The message never leaves the screen. The second step reuses the model's call
id `call_say` under a new key, and the call fails: the live text is withdrawn,
and once the failure is stored the part is a tool card with `isError`.

The two watches are a transcript watch (`02`, claiming the page `01` with its
`heldCopy`) and a display watch with tool and message frames (`03`). Each
`NN-transcript-notice` and `NN-display-notice` is one notice, numbered in the
order the app receives them.

| File | What it shows |
| --- | --- |
| `01-page` | The chat before the run, with `acceptHeldCopy`. |
| `04`–`06` | The watches open: the display watch's baseline, and two `matched` transcript notices with no new rows as the run starts. |
| `07-display-notice` | The live text and the message as the model writes them. |
| `08-transcript-notice` | The stored step `m3`: `Checking.`, the message **pending** at part 1, and the four calls without results. |
| `09-display-notice` | `display_end`: the stored step now holds the live words. |
| `10-display-notice` | The four calls start. The message call has no tool frames. |
| `11-display-notice` | `board`, `ask` and the quick `bash` end, out of order. The message call's end withdraws nothing. |
| `12-page-reopened` | An app that opens the chat now: `m3` still holds the message pending. |
| `13-transcript-notice` | The results are stored: `diverged` from `m3`, whose message is now sent (no `pending`, with `level`) and whose calls have their results, then `m4`. |
| `14-display-notice` | The slow `bash` ends. |
| `15-display-notice` | The second step's message is written live, then withdrawn: its call failed. |
| `16-transcript-notice` | The second step `m5`, stored: its message pending. |
| `17-transcript-notice` | The failure is stored: `diverged` from `m5`, whose call is a tool card with `isError`, then `m6`. |
| `18-display-notice` | `display_end` as the run finishes. |

`16` shows a message whose call has already failed live, until `17`. Model
Runner's per-call outcomes (runner contract `call_outcomes`) will let the
stored copy turn it into a tool card when the call ends rather than when its
result is stored.

`SHA256SUMS` covers every file but this README.
