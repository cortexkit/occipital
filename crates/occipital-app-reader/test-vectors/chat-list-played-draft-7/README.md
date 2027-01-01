# Chat list playback, draft 7

Each file replays a runner recording with synthetic words. `opened` is the first watch answer, `notices` its changes, and `screen` the final list after the app applies those changes.

Compared with [draft 6](../chat-list-played-draft-6/), `chat.content.lastCall` names the last tool call between steps of an open turn when no tool is running. It disappears when the turn ends. The `opencode2` recording includes this transition.
