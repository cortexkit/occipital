# The person's commands through Occipital (phone-commands-v4)

What the apps get from Occipital's `user-commands/v1` relay. The apps build their
command palette from these answers.

This one set replaces `phone-commands-v1` to `-v3`, which were recorded from working
agents in November 2026. The answers are the recorded ones, with invented names for
sessions, runs and requests, and without the agents' token use. Where Magic Context
changed an answer between those sets, the later one is here. Its `flush` and `status`
steps come from an earlier build than the list in `14`, which has `wrapup` as well.

Each step is a request file (`*.request.json`, the `{method, params}` the app sends)
and the reply (`*.json`): `{"result": …}` for an answer, or the error body
`{code, message, detail?}` for a refusal.

| Files | Step |
| --- | --- |
| `01-details-broca` | `session.details` with `commandSubject: true` for an agent on Broca. `subject` is `{runner: "broca", harness: "broca", session}`. |
| `02-details-opencode2` | The same on OpenCode 2: `{runner: "thalamus-harness", harness: "opencode2", session}`. |
| `03-details-pi` | The same on Pi: runner `thalamus-harness`, harness `pi`. |
| `04-details-opencode1` | An agent of the OpenCode 1 plugin (harness `opencode`): refused `invalid_request`. Occipital doesn't read those chats, so they have no subject and no commands. |
| `05-list-opencode2` | `commands.list`: Magic Context's `flush` and `status`. A request wraps the subject from the details as `{kind: "session", session: <subject>}`. |
| `06-preview-flush` | `flush` preview: `available: true` with its facts and the figure `Context after`. |
| `07-preview-status` | `status` preview: the facts and the table under the column `Now`. |
| `08-run-flush-stale` | A run under a version no preview gave: `outcome: "preview_stale"`. Nothing ran. |
| `09-unknown-module` | A preview naming a module that declares no commands: refused `unknown_command`. |
| `10-preview-flush-available` | `flush` preview for another agent, with the version to run under. |
| `11-run-flush-scheduled` | The run under that version: `outcome: "scheduled"` with three facts. It takes effect with the agent's next request. |
| `12-run-flush-repeat` | The same request again, same `request_id`: answered from the module's stored reply, byte for byte as `11`, and nothing runs twice. |
| `13-preview-flush-unavailable` | `flush` preview while everything queued is still in the recent tail: `available: false`, reason `queued_in_recent_tail`. |
| `14-list-opencode2` | `commands.list` with AFT's `status`, then Magic Context's `flush`, `status` and `wrapup`. |
| `15-list-broca` | The same for an agent on Broca: the same four commands. |
| `16-preview-aft-status-opencode2` | AFT `status` preview: facts for text search, code map, errors, warnings and running shells, and a table of each index's state and file count. |
| `17-preview-aft-status-broca` | The same for an agent on Broca. |
| `18-preview-aft-status-not-bound` | AFT `status` for a session AFT serves no project for: `available: false`, reason `not_bound`. |
| `19-preview-wrapup-opencode2` | Magic Context `wrapup` preview with `messages_to_keep: 20`: its effect, and facts for the messages to summarize, the raw history's size, the messages that stay raw and the summarizer's state. |
| `20-preview-wrapup-not-managed` | `wrapup` for a session Magic Context doesn't manage: `available: false`, reason `not_managed`. |

## Verify

```sh
(cd crates/occipital-app-reader/test-vectors/phone-commands-v4 && shasum -a 256 -c SHA256SUMS)
```
