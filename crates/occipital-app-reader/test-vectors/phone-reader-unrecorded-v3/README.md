# phone-reader-unrecorded-v3

This set supersedes `phone-reader-unrecorded-v2`, which remains frozen. In v2 a
session Entorhinal has no record of was read only, whatever its plan granted.
Now its runner decides from the session's plan: when the plan names Chat Views
a sender, the replies carry that `sender`, and sends, Stop and uploads go to
the runner. This is how a quick session works: no agent owns it, so
Entorhinal has no record of it.

A Broca session Entorhinal has no record of (`mc-dream:1.59:0.0` here). Chat
Views opens it straight on Broca, which decides whether the session exists and
what Chat Views may do there. Each file is the reply Chat Views' own handlers
serve against a test runner that, as both real runners do, says when a head
grants Chat Views nothing (`head_sender`). The app names the session as it
always does (`session`, `harness`), with no new parameter.

- `01-newest-page.json`: the newest page. The session's plan names Chat Views a
  sender, so `sender` is the runner's grant: show the composer, and Stop when
  `sender.interrupt` is true. Each row's `network` is `unknown`, because Chat
  Views has no network facts for the session.
- `02-matched-claim.json`: a claim on that page, `matched` with the new row.
  The same holds.
- `03-details.json`: `session.details` with `commandSubject: true`. It has the
  `sender`, but no `subject`, so the app lists no commands for it.
- `04-details-no-grant.json`: the same details when the plan names Chat Views
  no sender, as for one of Magic Context's dreamer runs. There's no `sender`
  and no `senderUnknown`: show no composer and no Stop.
- `05-details-once-recorded.json`: the same details once Entorhinal records
  the session. Chat Views opens it again through Entorhinal, so `subject` comes
  back too.

Such a session has no project folder. A file goes only into the prompt:
`upload.begin` refuses a file for the folder, one the model can't take, or one
too large to send with `media_unsupported`, and so does `upload.place`. A
session no runner has, or one whose plan doesn't let Chat Views read it, is
refused by its runner as any read is: a never-written session as
`session_unknown`, a plan that doesn't name Chat Views as `chat_not_readable`.
