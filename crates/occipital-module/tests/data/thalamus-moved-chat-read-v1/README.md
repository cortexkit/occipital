# A chat that moved to another computer, as `session.read` serves it

Recorded on 25 December 2026 from the real Claude Code 2.1.358 with a stand-in model, through Third-Party Harnesses
`e433e4cc15a1795f478e9fbe58390f44c74468d5`. All words are made up.

- `old-computer.json`: the answer (`limit` 50) before the move.
- `new-computer.json`: the answer on the other computer after the move, before any new turn.

Two runs with seven messages. The new computer has no record of these runs. Until now every message of such a run said
`run.final: false`, so an app showed no answer of it. Now a run without a record counts as over: its last message says
`final: true`, on both computers the same one (ordinals 3 and 7).

A chat that moved earlier reads right as soon as the new program runs; nothing in its store has to change.
