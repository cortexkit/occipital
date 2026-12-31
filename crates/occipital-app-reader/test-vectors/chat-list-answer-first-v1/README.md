# chat-list-answer-first-v1

What an app hears when the agent is idle, the person writes, and the first words of the answer come before the runner says that it stored the message. Synthetic; written by `app_reader/broca/tests/chat_list_cases.rs` from the module's own answers. Versions are counted from 1, and the times are made up.

`answer-first.json` holds what came on the watch, in this order:

| Member | What happened |
| --- | --- |
| `opened` | The app opens the chat. An older message, `c-refused`, wasn't delivered and stands below everything. |
| `written` | The person writes `c-1`. It comes as `waiting`. |
| `answerBegins` | The first word of the answer `m6#k0` arrives. `c-1` isn't stored yet, so neither has a number. The answer's `place` is that of `c-1` with a dot and five digits behind it, so it stands right below `c-1`. `c-1` is no longer `waiting`. |
| `answerGrows` | The next word. |
| `questionStored` | The message can be read. `c-1` and the answer get their numbers in one notice, with the same names and in the same order. A line that the host had stored before the message comes in above both. |
| `answerStored` | The whole answer is stored. |

## The rule

- An entry whose `place` begins with `~` isn't always a message of the person. It can be a `passage`, a `say`, `thinking` or a `call` of the answer to one.
- An answer can change its `place` once, together with the message it answers. Its `id` and its words stay, and nothing on the screen moves.
- Usually this takes a fraction of a second, because the module reads the chat again as soon as such an answer begins.
