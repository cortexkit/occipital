# phone-reader-read-cause-v1

What the apps receive when a runner can't serve a chat read for a moment and
says why.

Such a read reaches the app as `provider_unavailable`, as before, and the app
retries it as before. When the runner gave a reason, the refusal now carries it
as `detail.cause`, so the app can say why it waits:

- `key_unavailable`: Broca has just started and is still loading the key that
  opens its chats. It lasts a few seconds, longer only while the credential
  vault is away. "Chats are still unlocking after a restart" fits.
- `credentials_unavailable`: the credential vault's listing is unavailable for
  the moment.

A cause is passed on only when it is a short code: lowercase letters, digits
and `_`, at most 64 bytes. A refusal without one carries no `detail`, as
before. Key the line on the cause, never on `message`, which is free text. Any
cause the app doesn't know is treated as the runner being away.

Only `provider_unavailable` carries a cause. A refusal under a code of its own
(`chat_not_readable`, `cursor_expired`, `session_unknown`, a media read's or a
plan view's) keeps its own detail, or none.

## Files

- `01-page-key-unavailable`: a newest-page read while Broca's key loads, with
  Broca's own refusal body.
- `02-details-key-unavailable`: a details read, the same refusal.
- `03-page-credentials-unavailable`: a newest-page read while the vault's
  listing is unavailable.
- `04-page-no-cause`: a refusal with no cause: no `detail`.
- `05-page-cause-not-a-code`: a cause that isn't a code: no `detail`.

Each `.json` file is the error frame Occipital's real request handling sends,
`{code, message, detail?}`. Each `.request.json` file is the request.
`SHA256SUMS` covers every file but this README.
