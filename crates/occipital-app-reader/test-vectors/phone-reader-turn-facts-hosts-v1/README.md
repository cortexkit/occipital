# phone-reader-turn-facts-hosts-v1

What each host's own recording gives an app that asks for `turnEnds` and `turnSaid` (`acceptTurnEnds: true`, `acceptTurnSaid: true`), each beside the same newest page asked without them. The runner bodies are real recordings, copied byte for byte into `crates/occipital-module/tests/data/` and fed through Chat Views' real handlers: Third-Party Harnesses' `thalamus-reply-method-v1` reads for OpenCode 2, Pi and Claude Code, and Model Runner's `broca-run-references-v1.1` (`head-tool`).

How the two fields work: `turnEnds` lists the rows the runner marks as the last message of their run. `turnSaid` names each turn end whose reply method is unknown, saying whether the turn sent a `say` message. A row that records its method (`replyMethod`) needs no `turnSaid` entry. An app marks a row `turnFinal` when either list names it. Without the opt-ins, neither field is sent.

- **OpenCode 2, Pi, Claude Code** (`01` to `06`): every message is attributed to a run, and each stamped reply records its method (`reader-say` is `say`, `reader-text` is `text`). The recording marks its runs' last messages on the tool row (`reader-tool`) and on `reader-old`, a reply that records no method. So `turnEnds` is `["reader-tool", "reader-old"]` and `turnSaid` is `{"reader-old": false}`. `reader-text` isn't the last message of its run in this recording, so no list names it and its text isn't a turn's answer. On OpenCode 2 the tool result is a `user` row, as that host stores it; on Pi and Claude Code it is a `tool` row.
- **Model Runner** (`07`, `08`): a tool call and two steps in one run. The run's last reply (`gb0c60414f970e222.18`) ends it, so `turnEnds` names it. Model Runner records no reply method yet, so `turnSaid` names it `false`, since the run sent no `say` message.
- **Claims on Model Runner's chat** (`09` to `12`), each asking for both:
  - `09`: the app holds the run's first three messages. No message ends a run yet, so `turnEnds` is empty and `turnSaid` is left out.
  - `10`: the run's last reply is stored, and the claim that follows is `matched`. It sends the reply among its `newTurns`, and both lists name it.
  - `11`: the app holds all four messages, but the run's end isn't stored yet, so no list names the last reply.
  - `12`: the end is stored, and the claim that follows is `matched` with no new rows. Both lists name the held reply. A claim answer covers every row it compared, from `vouchedFromMessageId`.

## Files

- `01-opencode2-both`, `02-opencode2-without`
- `03-pi-both`, `04-pi-without`
- `05-claude-code-both`, `06-claude-code-without`
- `07-broca-both`, `08-broca-without`
- `09-broca-before-the-end`, `10-broca-claim-new-end`
- `11-broca-end-not-stored`, `12-broca-claim-end-stored`

Each `.json` file is the response body, `{"result": …}`, and each `.request.json` file is the request. `SHA256SUMS` covers every file but this README.
