# phone-reader-around-message-v1

A chat opened at one of its stored messages with `aroundMessageId`, as the apps
open a run at its first reply. It is the same chat on every runner: two turns,
each answered with a tool call and a reply. Each runner's own recorded answers
stand in for the runner, so the ids are the ones each host really writes:

| Prefix | Runner and host | First reply's id |
| --- | --- | --- |
| `model-runner` | Model Runner | `g53b64b848923053f.8` |
| `opencode2` | Third-Party Harnesses, OpenCode 2.5.1 | `msg_2762356d60014AH38pVFFbTc8o` |
| `pi` | Third-Party Harnesses, Pi 1.10.0 (journal ids) | `9bad3358` |
| `claude-code` | Third-Party Harnesses, Claude Code 2.1.346 | `msg_conformance_1` |

A run's `first_reply` and each step's `message_id` are these same ids, so a
run's link lands on its first reply on every runner. Each `<prefix>-NN-….json`
file is the reply frame Chat Views' handlers serve, and the
`….request.json` beside it is the request.

- `01-newest-page`: the newest page (`limit: 20`), every stored message.
- `02-around-turn-1`: `aroundMessageId` naming turn one's first reply, with
  `limit: 2`. `limit` counts per side: up to 2 messages before the anchor and
  up to 2 after it. `anchorOrdinal` is the anchor's ordinal. The page reaches
  the chat's start (`reachedStart: true`), and `nextAfterOrdinal` says where
  the next page after it starts.
- `03-around-turn-2`: the same for turn two's first reply. Nothing follows it,
  so there's no `nextAfterOrdinal`.
- `04-around-unknown`: an id the chat never had. It is refused
  `message_not_found`, and `detail.version` names the chat's version, so the
  app can say the message is no longer in the chat.

Every page carries the chat's `version`, as any page does.
