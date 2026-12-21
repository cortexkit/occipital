# phone-reader-call-outcomes-v1

The run of `phone-reader-say-pending-v1` from a runner that declares
`call_outcomes` (runner contract §4.7.2): before it says live that a call
ended, it records how, so a read right after shows it. The two watches, the
stored messages, the live events and their times are the same; only what the
stored step says about its calls differs. Every file is served through Chat
Views' real request handling from a fake runner, and all text is synthetic.

An app needs nothing new to read it. A finished call's part carries the same
members its stored result gives it, `outputBytes`, `finishedAtMs`, and
`isError` or `unanswered`, from the moment the call ends. Its output isn't
stored yet, so an exact read of the call has no `content`, and the row says so
in `fullContentUnavailable`.

| File | What it shows |
| --- | --- |
| `01`–`10` | As in `phone-reader-say-pending-v1`: the page, the two watches, the live text, the stored step with its message **pending**, and the calls starting. |
| `11-transcript-notice` | Four calls ended out of order: `diverged` from `m3`. The message is sent (no `pending`, with `level`), `ask`, the quick `bash` and `board` are finished, and only the slow `bash` still runs. |
| `12-display-notice` | The same ends, live. |
| `13-page-reopened` | An app that opens the chat now gets the same `m3` as in `11`. |
| `14-transcript-notice` | The slow call ended and the step's results are stored: `diverged` from `m3`, where only the slow call's part changed, then `m4`. |
| `15-display-notice` | The slow `bash` ends, live. |
| `16-display-notice` | The second step's message is written live, then withdrawn: its call failed. |
| `17-transcript-notice` | The second step `m5`, stored: its call is already a tool card with `isError`, before its failure is stored. |
| `18-transcript-notice` | The failure is stored as `m6`. `m5` doesn't change. |
| `19-display-notice` | `display_end` as the run finishes. |

`11` and `12` are the same ends on two streams, so an app may get either
first. A runner that ends the calls further apart sends one notice for each
end rather than one for all.

`SHA256SUMS` covers every file but this README.
