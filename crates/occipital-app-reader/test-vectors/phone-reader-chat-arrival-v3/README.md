# OpenAI Chat replies in arrival order, v3

This set replaces `phone-reader-chat-arrival-v2`, which stays published unchanged. Its chats, watches and stored replies are v2's, and every watch file is byte for byte v2's. What changed: both page reads now ask for the turn facts the apps fold a chat with, `acceptTurnEnds` and `acceptTurnSaid`, as an app does. So each page carries, outside its rows:

- `turnEnds`: the id of the row that ends each turn the page covers.
- `turnSaid`: for each such turn, whether it sent a `say` message. Here every turn is `false`.

These recorded replies name no `replyMethod` (Model Runner recorded them before it stored reply methods). So the language library decides a turn's final plain answer from its `turnSaid` entry. A turn whose entry is `false` shows its final text as the answer. A page read without `acceptTurnSaid` (v2) leaves every turn undecided, and the library then shows no final answer for it.

What the apps receive for Model Runner's OpenAI Chat replies once Model Runner stores them in the order their pieces started streaming. Text and reasoning are each stored whole, in the order they started, and calls come at the end.

Served through Chat Views' handlers from Model Runner's recording `chat-arrival-order-v1.1` (SHA256SUMS `38452937…`). Each case but the last is one run: a first step with the pieces below, then a second step with one text piece. That second step's row ends the turn. For each case:

- `<case>-01-session.display_watch.request.json` and `<case>-NN-watch-notice.json`: the ordered watch (`acceptOrderedFrames` with tool and message frames) and every notice it sent during the run, as in v2.
- `<case>-page-ordered`: the stored replies on a page read with `acceptOrderedFrames`, `acceptTurnEnds` and `acceptTurnSaid`. Each part carries the `order` its block was last announced at.
- `<case>-page`: the same page without `acceptOrderedFrames`. Stored parts carry `order` for every reader, so its body is byte for byte the ordered page's here; only the request differs.

The cases:

- `text-first`: stored `[text, reasoning, tool]`; the turn ends at its second step.
- `reasoning-first`: stored `[reasoning, text, tool]`; the turn ends at its second step.
- `call-only`: a call and nothing else; the turn ends at its second step.
- `call-before-text`: the call streamed first, the feed resets, and the reply is announced again as text 0, call 1; the turn ends at its second step.
- `final-text-first`: a final answer with no call, stored `[text, reasoning]`. This one row is the whole turn, and its text is the answer.
