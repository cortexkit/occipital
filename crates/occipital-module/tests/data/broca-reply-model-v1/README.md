# `reply_model`: which model wrote a reply

One synthetic chat, as Model Runner answers it. `read-request.json` holds the params of
`session.read`, `history-request.json` those of `session.history` in its display form. Each has two
answers, both the `result` alone, indented here:

| File | |
| --- | --- |
| `read-with-reply-model.json` | the page once Model Runner serves `reply_model` |
| `read-without-reply-model.json` | the same page as it is today |
| `history-with-reply-model.json` | the display rows then |
| `history-without-reply-model.json` | the display rows today, which are the same bytes |

| Message | Reply | `reply_model` | the row's `model` |
| --- | --- | --- | --- |
| 2 | came with a move from another harness | `anthropic`, `claude-sonnet-5` | `anthropic/claude-sonnet-5` |
| 4 | came with the same move, and nobody recorded its model | absent | absent |
| 6 | Claude's | `anthropic`, `claude-opus-5` | `anthropic/claude-opus-5` |
| 8 | after a change of the model | `openai`, `gpt-5.6` | `openai/gpt-5.6` |
| 10 | of the fallback, after the provider refused with a content filter | `anthropic`, `claude-opus-4-8` | `anthropic/claude-opus-4-8` |

Message 10 also has `model_fallback`, whose `requested` is the model that refused. `reply_model`
names the one that answered.

The replies come from a scripted provider without a clock, so their times are 1.

`SHA256SUMS` covers every other file. The test `each_reply_names_the_model_that_wrote_it` in
`broca-module` writes them all.
