# phone-reader-chat-not-readable-v2

What the apps receive when they read a chat whose agent doesn't let the apps
read it. This version asks with the chat list; v1 asked with the reads it
replaced.

A session's plan names who may read it. When the plan names readers without
Occipital, or names none, which admits only the session's owner, the runner
refuses every read `scope_owner_mismatch`. That refusal is not retryable: only
a plan the owner sends can change it. Occipital passes it on as
`chat_not_readable`, never as `provider_unavailable`. So the app stops reading
that chat and shows one line instead: "This chat can't be shown in the app."

The code is the refusal's own `code`, on every read and on the opening of a
watch. It carries no `detail`. Every other refusal of a read keeps its usual
code.

## Files

- `02-details`: a details read.
- `03-exact-read`: a read of one message by its ordinal.
- `04-chat-watch`: the opening of a chat watch.
- `05-chat-read`: a read of the chat list.

Each `.json` file is the error frame Occipital's real request handling sends,
`{code, message}`, for a runner that refuses with the body Thalamus sent on
29 Nov 2026 (`scope_owner_mismatch`, "only the session's owner may do this").
Each `.request.json` file is the request. `SHA256SUMS` covers every file but
this README.
