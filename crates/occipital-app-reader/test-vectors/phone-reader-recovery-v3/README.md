# phone-reader-recovery-v3

This set replaces `phone-reader-recovery-v2`, which stays frozen. `05-page-plan-too-large` is now served: a page no longer waits for the plan to decide how its `say` calls draw, since each reply records its own method. Its `say` call, in a reply that records none and has no message record, is a tool card.

Each numbered `.request.json` is sent through the app reader; the matching `.json` is the response or refusal body the app receives. The runner and storage fixtures are synthetic.

| Files | What they show |
| --- | --- |
| 01 | The runner finished the send without delivering it. The reply is terminal `not_delivered`, not a successful receipt. |
| 02 | Stop could not verify how the run ended. It answers `provider_unavailable`, not a remembered `not_active`. |
| 03 | A prompt send cannot read `role.describe`, the runner's list of supported capabilities. Not knowing whether the runner takes files is not a refusal, so the send is held (`held: true`) and sent again under its own id once the runner answers. In v1 it was refused `provider_unavailable`; every other file is unchanged from v1. |
| 04 | A media read cannot obtain that capability list either; it does not report the file as unsupported. |
| 05 | The runner's plan is too large to read. The page is served anyway: each reply records its own method, so the plan decides nothing on it. Its `say` call has no recorded method and no message record, so it is a tool card. |
| 06 | Callosum did not attest a device. The reader refuses the route rather than admitting an operator. |
| 07 | A send with neither `clientMessageId` nor `send_id` now returns `invalid_request` before the runner can deliver it even once. |
