# Earlier messages that are kept aside, v1

A computer can hold an earlier part of a chat that it can't join with the chat again, because messages in between are missing. A chat here changed its harness: two parts belong to its earlier session and one to the session it has now. An app sees one chat with three.

- `chat.json`: the entry `chat` with `content.keptParts`. The member is missing for none, and while nobody can say.
- `list.json`: `session.kept_parts`, oldest first. `part` is an opaque name for the other calls. One part can't be read now and says why in `code` (an open string). `can_drop` says whether a deletion can be offered.
- `file.json`: `session.kept_part_file` once the file is ready. While it is being made, the answer is `{"state": "preparing", "retry_after_ms": …}`.
- `read.json`: `session.kept_part_read`, one piece of that file, as base64. Compare the SHA-256 of the whole file before the person gets it.
- `drop.json`: `session.kept_part_drop`. `dropped: false` means that it was gone already. Ask the person once more first.
- `refusals.json`: the five refusals about a part, with their details.

The runner's answers are the runner contract's own samples (`cortexkit-role-llm-runner` 0.10.134, `kept_parts`). The chat is invented.
