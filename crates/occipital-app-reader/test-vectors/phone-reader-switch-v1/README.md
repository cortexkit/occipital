# phone-reader-switch-v1

The chat a harness switch moves a Fonso to, as the apps read it from its
destination runner. A switch gives the Fonso a fresh session on the runner
it moves to, and an app opens that session like any chat, by its harness and
session id. Nothing carries over from the chat it left: its own page versions,
claims and live view.

Each reply is served through Chat Views' real request handling, so it is byte
for byte what an app receives. The runner's answers are Third-Party Harnesses'
recording of a private switch rehearsal
(`occipital-module/tests/data/thalamus-physical-return-open-1221-v1/`, copied
unchanged, SHA256SUMS digest starting `6583a47b09786011`). It returns a
synthetic chat to OpenCode 2.5.1 as the session `ses_chat_c`, in two
variants, each its own rehearsal with its own store:

- `unchanged`: the chat returns as it left, five messages.
- `changed`: a new turn was added before the return, seven messages.

What the destination stores isn't the original chat's text. Its first two
messages hold the summary the switch inserts, and the fifth a shortened tool
result; the recording's README says so. Its calls carry keys of the new
session and no schema pins, so no tool record joins them and each draws as the
apps' plain tool row with its stored status.

| File | What it shows |
| --- | --- |
| `<variant>-01-newest-page` | The newest page, asking for `acceptTurnEnds` and `acceptTurnSaid`: every stored message in the runner's ordinals. The messages carry no run ids, so there is no `turnEnds`; `turnSaid` decides each turn by the person's next message, `false` for both. |
| `<variant>-02-older-page` | `beforeOrdinal: 4, limit: 3`: the three oldest messages. |

`SHA256SUMS` covers every file but this README.
