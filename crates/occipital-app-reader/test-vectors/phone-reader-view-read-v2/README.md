# phone-reader-view-read-v2

v1's exchanges, byte for byte, plus the view whose reads the page asks
(`10-views`) and its row and page templates (`11-template-row`,
`12-template-page`). The view also declares a read without a name, and the
README says which exchanges reached the provider.

A call's declared reads (tool-display §6): text a call's page shows now that
no write holds, such as the latest output of a command still running in the
background. A tool's view declares each read by name, with the operation its
provider answers and where the call holds the read's ids: its input, record,
completion or detail.

When a page opens, the app asks `session.view_read` once for each read in
the view's `reads` (from `display.views`) that has a `name`. A read without a
name is never asked. The template document's own `reads` member is a
different, older list, and is always `[]`. While the page stays open, the app
asks again when a records-watch notice names the call. The request:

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
`taskId`. The other hasn't answered yet. Their view declares five named reads:
`output` (ids from the record's `taskId`), `files` (ids from the input's
`paths`), `summary` (ids from the completion's `taskId`), `slow` and `audit`.
It also declares `bash.tail` without a name, which no page asks.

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

- `10-views`: the view, with its six `reads` as the writer declared them.
- `11-template-row`, `12-template-page`: its templates, by digest.

The provider was asked in 02, 03, 07 and 08. The other refusals never reached
it. Every name, id and output is invented.
