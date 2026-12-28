# A refusal before the runner accepted the message

`before.json` holds a waiting list entry, the retry parameters and the refusal. The entry has `rev: 0` because the chat list has not yet assigned it a version. Chat Views accepted the message locally, but the runner refused it. The original stays on the list and the retry sends nothing.
