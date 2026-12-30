# When the spending check times out

Each file is an independent `session.chat_read` result. The chat is invented. The test builds the final `session.head` reply from Model Runner's recorded run status and uses recorded send receipts rather than waiting for a real timeout.

Both runs end with `lastRun.error.providerCode: spend_check_unavailable`. Only `unstarted.json` has an unsent `c-1` that the person can send again as a new message. In `started.json` the message is already in the chat. Do not send it again.
