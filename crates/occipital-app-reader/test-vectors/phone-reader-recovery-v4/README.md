# phone-reader-recovery-v4

This set replaces `phone-reader-recovery-v3`, which stays frozen. In `05-page-plan-too-large`, the call of `say` that still runs is a message that waits (`pending`) and no longer a tool card: nothing says whose call it is while the plan can't be read, and a tool card would turn into a message under the person's eyes. Every other file is unchanged from v3.

Each numbered `.request.json` is sent through the app reader; the matching `.json` is the response or refusal body the app receives. The runner and storage fixtures are synthetic.

| Files | What they show |
| --- | --- |
| 01 | The runner finished the send without delivering it. The reply is terminal `not_delivered`, not a successful receipt. |
| 02 | Stop could not verify how the run ended. It answers `provider_unavailable`, not a remembered `not_active`. |
| 03 | A prompt send cannot read `role.describe`, the runner's list of supported capabilities. Not knowing whether the runner takes files is not a refusal, so the send is held (`held: true`) and sent again under its own id once the runner answers. In v1 it was refused `provider_unavailable`; every other file is unchanged from v1. |
| 04 | A media read cannot obtain that capability list either; it does not report the file as unsupported. |
| 05 | The runner's plan is too large to read. The page is served anyway. An answered `say` call in a reply that records no method, with no message record, is a tool card; one that still runs is a message, marked `pending`. |
| 06 | Callosum did not attest a device. The reader refuses the route rather than admitting an operator. |
| 07 | A send with neither `clientMessageId` nor `send_id` now returns `invalid_request` before the runner can deliver it even once. |
