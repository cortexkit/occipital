# phone-reader-view-read-v1

A call's declared reads (tool-display §6): text a call's page shows now that
no write holds, such as the latest output of a command still running in the
background. A tool's view declares each read by name, with the operation its
provider answers and where the call holds the read's ids: its input, record,
completion or detail.

When a page opens, the app asks `session.view_read`:

```json
{"session": "…", "harness": "broca", "messageId": "…", "callKey": "…", "read": "output"}
```

`messageId` is the message holding the call, as the page served it. Chat
Views reads that message from the chat's runner first, so the runner decides
that the app may read the chat, and the call's input comes from the runner,
never from the app. It takes the ids where the view says, asks the provider
whose view declares the read, and passes the provider's answer on unchanged.
Nothing is kept: each opening of a page reads again, since a read shows what
is true now. What an answer holds is the provider's; the page's template
reads it as `view.reads.<name>`.

## Refusals

| Code | Meaning | What the app does |
| --- | --- | --- |
| `read_not_declared` | the call's view declares no read of that name | final |
| `read_ids_absent` | the call holds no ids where the read takes them from | final |
| `not_found` | the named message holds no such call | final |
| `read_unavailable` | the provider didn't answer, or the call hasn't answered yet | retry later (`detail.retryable: true`) |
| `read_refused` | the provider refused; its code is `detail.providerCode` | final |

## Files

The chat is on Model Runner. It holds two `bash` calls. One has answered and
still runs in the background as task `bg_7f3a`; its record names the task as
`taskId`. The other hasn't answered yet. Their view declares five reads:
`output` (ids from the record's `taskId`), `files` (ids from the input's
`paths`), `summary` (ids from the completion's `taskId`), `slow` and `audit`.

- `01-page`: the page. The first call is in message `m2`.
- `02-read-record-ids`: `output`. The provider was asked with the call and
  `["bg_7f3a"]`, and its answer is passed on.
- `03-read-input-ids`: `files`. The ids are the input's `paths`.
- `04-not-declared`: `diff`, which the view doesn't declare.
- `05-ids-absent`: `summary`. The call has no completion yet.
- `06-not-in-message`: `output`, naming message `m1`, which holds no call.
- `07-provider-unavailable`: `slow`. The provider didn't answer in time.
- `08-provider-refused`: `audit`. The provider refused with its own code.
- `09-call-running`: `output` of the call that hasn't answered. A runner
  serves a message whole only once its calls have answered, so this is
  retried later.

Only 07 and 08 reached the provider. Every name, id and output is invented.
