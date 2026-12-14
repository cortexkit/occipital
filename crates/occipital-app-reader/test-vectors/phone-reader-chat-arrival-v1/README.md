# OpenAI Chat replies in arrival order, v1

What the apps receive for Model Runner's OpenAI Chat replies once Model Runner stores them in the order their pieces started streaming. Text and reasoning are each stored whole, in the order they started, and calls come at the end. These replies use the ordered feed like Model Runner's other providers. Chat replies from runs admitted before the change stay unordered, as in `phone-reader-ordered-v6`'s `openai-chat-unordered` case.

Served through Chat Views' handlers from Model Runner's recording `chat-arrival-order-v1` (SHA256SUMS `e9aec26c…`). Each case is one run: a first step with the pieces below, then a second step with one text piece. For each case:

- `<case>-01-session.display_watch.request.json` and `<case>-NN-watch-notice.json`: the ordered watch (`acceptOrderedFrames` with tool and message frames) and every notice it sent during the run. The first `display_gap` is the reset every watch starts with.
- `<case>-page-ordered`: the stored replies on a page read with `acceptOrderedFrames`. Each part carries the `order` its block was last announced at.
- `<case>-page`: the same page without the opt-in. Stored parts carry `order` for every reader, so it's byte for byte the ordered page here. The opt-in adds only `liveIDs`, which a Model Runner reply streamed under its stored id doesn't need.

The cases:

- `text-first`: text started before reasoning. Announced as text 0, reasoning 1, call 2, and stored in that order: `[text, reasoning, tool]`. Text comes before reasoning in a stored Chat reply only in this case.
- `reasoning-first`: reasoning 0, text 1, call 2, stored `[reasoning, text, tool]`, as today.
- `call-only`: a call at 0 and nothing else.
- `call-before-text`: the call streamed before the text. It's announced at 0, then the feed resets (a second `display_gap`), and the reply is announced again in its stored order: text 0, call 1. The running call is sent again after its new block. An app drops the call it drew at 0 at the reset and draws the blocks announced after it. The stored row replaces them by `messageID` and `order`.

An app needs nothing new: these are the ordered feed's existing frames and rules.
