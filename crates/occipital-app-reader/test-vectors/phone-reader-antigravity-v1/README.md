# phone-reader-antigravity-v1

A chat with Google's Antigravity agent, which Thalamus hosts as the harness
`antigravity`, as Chat Views serves it. The apps name the harness on each
request (`"harness": "antigravity"`), as they do for `opencode2`,
`claude-code` and `pi`. Chat Views reads it like Thalamus's other hosts and
serves it in the same row shape, so an app needs nothing new to draw it.

Antigravity stores one step per message: the person's prompt, each model
step, and each tool step that answers a model step's calls. The runner
contract's `gemini-steps` projection gives each step its row and takes the
row's role from the step's kind. A tool step's result joins its call in the
model step's row (`outputBytes`, and the result itself on an exact read). The
tool step's own row then holds no parts, as a Claude Code tool-result row
does.

The rows come from Thalamus's recording `thalamus-antigravity-chat-v1`: one
turn of Antigravity agent 1.5.29 on Linux, against a stand-in for Google's
service, with a stand-in `echo` tool. The text is synthetic.

## Files

- `01-page`: the newest page. Four rows: the person's message; the model's
  words with its `mcp_thalamus_echo` call, its 14-byte result joined; the
  tool step, with no parts; and the final reply. That route serves no display
  facts yet, so the replies have no finish time and their `completion` is
  `unknown`.
- `02-details`: the chat's details after the turn: the model
  `antigravity-gemini-4-neon` from `google`, and the last run completed.
