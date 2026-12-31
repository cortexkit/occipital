# chat-list-draft-14

The [chat-list-draft-11](../chat-list-draft-11/) cases as Chat Views serves them now. Two things are different:

- The list's `log` has another form, so an app reloads an older copy once. Notices attached to different calls have different entry IDs, also when their sender uses a send ID again. Treat the log and the entry IDs as opaque strings.
- `sender.retryUnsent` in the entry `chat` says whether `session.retry_unsent` works in this chat: `false` while the chat's runner can't check a retry. An older Chat Views has no such member.
