# phone-reader-harness-not-installed-v1

What an app receives when it sends a message to a chat whose harness has no
program that runs on the computer: a computer set up a minute ago, one a chat
moved to, or one whose copy was removed.

`session.enqueue_user_message` is refused `runner_refused` with

```json
{"class": "final", "runnerCode": "harness_not_installed", "harness": "claude-code"}
```

- `runnerCode` `harness_not_installed`: no copy is on the computer.
- `runnerCode` `harness_broken`: the only copy is known not to work.
- `harness`: the harness to install, as the chat's `harness` is spelled:
  `claude-code`, `antigravity`, `opencode2` or `pi`. Third-Party Harnesses
  installs the first two for a person (`harness.install`); the others have to be
  installed by hand. It can be absent, so fall back to the chat's own harness.

`class` is `final` because waiting doesn't help. **The words aren't lost:**
nothing was recorded, so the app keeps them, offers the install, and sends the
same message again under the same `clientMessageId` afterwards. It then goes
through as if sent for the first time.

Reading the chat isn't affected, and neither is a chat whose harness still runs.

An older Occipital sends the same refusal without `harness`. An older
Third-Party Harnesses refuses such a message with other codes.

| Files | Case |
|---|---|
| `01-send-not-installed` | No copy of Claude Code is on the computer |
| `02-send-broken` | The only copy of Claude Code is known not to work |
| `03-send-again-after-install` | The message of `01` once more, with a working copy: accepted |

The refusals are Third-Party Harnesses' own (`thalamus-harness-not-installed-v1`).
`NN-*.request.json` is the app's request `{method, params}`, and `NN-*.json` the
reply, byte for byte what an app gets. A refusal's `message` is for logs; the app
words its own sentence. `SHA256SUMS` covers every file but this README.
