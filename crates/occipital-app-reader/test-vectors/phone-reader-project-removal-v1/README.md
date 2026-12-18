# phone-reader-project-removal-v1

Chat Views' part when the person removes a project, as the desktop is served it. Each request goes through the app reader's real serving path on the trusted desktop's route. Agents and Projects' receipts and Agent Coordination's `project.removal_deleted_chats` answers are stood in for, in the shapes they serve.

There are three chats on one computer:

- `ses-a`: one tool card, its output, three notices, a waiting-list line, a delivered message's receipt, and one message still being resent.
- `ses-b`: the same without the receipt and the message being resent.
- `ses-c`: only a message still being resent.

## Files

- `01-preview`: the preview of all three. `display` counts the two chats with cards (2 cards, 2 outputs of 22 bytes, 6 notices). `send_records` counts all three chats: 2 messages still being resent (`held`, never deleted) and 3 other message records.
- `02-status-no-receipt`: before any receipt names the review.
- `03-status-waiting`: the receipt selects both groups, and Agent Coordination's chat group is still pending. Every group waits.
- `04-status-done-one-chat-kept`: Agent Coordination deleted `ses-a` and `ses-c` and kept `ses-b`. `ses-a` loses its card, output and notices (5) and its 2 message records. `ses-b` keeps everything (5 and 1). Both messages still being resent stay.
- `05-preview-one-chat`, `06-status-changed-line`: a review of `ses-b` with only `send_records` selected. Its waiting-list line changes state after the review, so it stays (`changed: 1`), and the unselected `display` group is untouched (`none_removed`).
- `07-preview-again`, `08-status-verdict`: Agent Coordination answers the removal with a verdict, so nothing is deleted (`none_removed` in both groups).
- `09-preview-display-only`, `10-status-display-only-waiting`: a review of `ses-b` with only `display` selected, while Agent Coordination's chat group is pending. The unselected `send_records` group waits too (`selected: false`, zeros), and reports `none_removed` with everything kept once the chats are settled.
- `11-status-review-expired`: a receipt naming a review this computer no longer holds.
- `12-preview-held-only`: a preview of `ses-c` alone. Its only message is still being resent, so there is nothing a removal deletes: `held: 1`, `records: 0`.
- `13-preview-empty`: refused `invalid_params`, since a preview needs 1 to 1,000 chats.
- `14-preview-computer-unknown`: refused `computer_unknown` while this computer's id isn't known yet.

While a removal waits, every group shows zeros. Groups finish one at a time, `display` then `send_records`, so a removal still `waiting` can briefly hold a `done` group; a `done` removal never holds a waiting one.

In each group's status, `deleted + alreadyGone + changed + kept` equals what the preview counted: `cards + outputs + notices` for `display`, and `records` for `send_records`. Messages still being resent (`held`) are outside these totals and are never deleted.

Each `.json` file is the reply body as sent (`{"result": …}`, or the error frame's body), and each `.request.json` file is the request. `SHA256SUMS` covers every file but this README.
