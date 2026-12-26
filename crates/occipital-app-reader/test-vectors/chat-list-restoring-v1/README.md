# chat-list-restoring-v1

What an app receives when it reads a chat, or sends to it, while the chat's data
are missing on this computer: after a backup was put back, or on a new computer.

**Reading** (`session.chat_read`, `session.chat_watch`, and `trouble` with
`troubleDetail` in the entry `chat` of an open chat). The app asks again by itself:

```json
{"code": "provider_unavailable", "detail": {"cause": "session_restoring", "reason": "needs_folder", "path": "/home/mara/meadow"}}
```

**Sending** (`session.enqueue_user_message`):

```json
{"code": "runner_refused", "detail": {"class": "transient", "runnerCode": "session_restoring", "cause": "needs_folder", "path": "/home/mara/meadow", "retryAfterMs": 5000}}
```

| `reason` when reading, `cause` when sending | What the chat waits for |
|---|---|
| `restoring` | It is being brought back, or waits for its turn. |
| `needs_folder` | The person has to choose its folder on this computer. `path` is the folder it had. |
| `still_used` | The computer that the backup is from still uses it. |
| `failing` | It couldn't be brought back yet. It is tried again. |
| `needs_owner`, only when sending | The chat can be read, but nobody on this computer answers for its account. `class` is `final`. |
| none | An older Third-Party Harnesses names no reason. |

`session_not_backed_up` is different: the messages are missing and the backup
doesn't hold them. When reading, it is the answer's own `code`, without a
`detail`, and the app stops asking until the chat is opened again. When sending,
it is the `runnerCode` of a `final` refusal.

An app words each state itself; a refusal's `message` is for logs. Treat a reason
the app doesn't know like none. The words of a refused message aren't lost: nothing
was recorded, so the app keeps them and may send them again under the same
`clientMessageId`.

`read-*` and `send-*` are the cases. `*.request.json` is the app's request
`{method, params}`, and `*.json` the reply, byte for byte what an app gets. The
runner's refusals are written by hand in the shape its reference describes.
`SHA256SUMS` covers every file but this README.
