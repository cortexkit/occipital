# phone-reader-turn-end-v1

A chat whose agent talks to the person through prefrontal's `say`, read with
`session.transcript_page`. The agent's plan names `sent` as the word that only
ends a turn (runner contract §9.27, `turn_end_word`): the word the agent ends a
turn with once it has said everything through `say`.

A reply part is marked `endsTurn: true` when it is the reply's last part, past
its reasoning, and its text, trimmed, is exactly the plan's word. The apps hide
a marked part and never match words themselves.

| Message | What it holds | Marked |
| --- | --- | --- |
| `m2` | The agent's `say` message | no |
| `m4` | Reasoning, then the text ` sent` with a line break | part 1 |
| `m6` | "I sent it to the team." | no: the word among other words |
| `m7` | The text `sent`, then a `read` call | no: the reply goes on |

| File | What the app receives |
| --- | --- |
| `01-page-with-word.json` | The newest page while the plan names `sent`: only `m4` part 1 carries `endsTurn` |
| `02-page-without-word.json` | The same chat while the plan names no word: no part carries `endsTurn` |

Each `NN-*.request.json` beside a file is the request that produced it. The
chat is made up. `SHA256SUMS` lists every file but this README. Checked by
`occipital-module/src/app_reader/broca/tests/turn_end_samples.rs`.
