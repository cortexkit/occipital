# phone-reader-archived-v1

What the apps receive when they read, or send to, a chat whose agent was
archived, from this computer's Occipital.

An archived agent lives on no computer: its chats are kept in an archive until
someone brings it back. The runner here keeps each of its sessions held for the
archive and refuses every read and send `session_held_elsewhere`, the same code
as for a chat whose agent moved to another computer. From llm-runner 0.10.6 the
refusal names the archive as `detail.archive`, 32 lowercase hex digits, and
never names a computer (`detail.holder`) beside it. Occipital passes it on with
the message "this chat's agent is archived".

The refusal is final. With `detail.archive` present, the app says the agent is
archived, keeps a send's words as a draft, and neither retries nor looks the
agent up on another computer. Without it, the refusal is the moved chat of
`phone-reader-read-moved-v1` and `phone-reader-send-moved-v1`, which are
unchanged.

No runner sends `detail.archive` yet. A runner starts only once it can keep a
session held for an archive, and it turns that on after every reader of this
refusal has passed the archive form.

## Files

- `01-page-archived`: a newest-page read, refused with Broca's own body for an
  archived agent's session (recorded from Broca's serve path).
- `02-details-archived`: a details read, refused the same way.
- `03-send-archived`: a send, refused with the runner contract's archive sample.

Each `.json` file is the error frame Occipital's real request handling sends,
`{code, message, detail}`. Each `.request.json` file is the request.
`SHA256SUMS` covers every file but this README.
