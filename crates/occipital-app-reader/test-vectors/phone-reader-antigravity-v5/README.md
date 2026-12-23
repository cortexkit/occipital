# phone-reader-antigravity-v5

A message that a person sends while an Antigravity Fonso works now joins the
running turn: it goes in after the tool call that is running. Before, it
waited until the turn had ended. `phone-reader-antigravity-v4` stays valid
beside this set; an app needs nothing new.

The runner bodies are Third-Party Harnesses' recording
`thalamus-antigravity-steer-v1.1` (copied byte for byte into
`crates/occipital-module/tests/data/`), fed through Chat Views' real handlers.
It is one turn of a real Antigravity agent 1.6.1. The text is synthetic, and
the tool `echo` is a stand-in, so no tool card exists for its `schemaPin`.

What happens: a turn starts and calls `echo`. While the call runs, the app
sends "Please also count the words." with `clientMessageId` `app-message-1`,
and Magic Context sends the Fonso a reminder. The call ends, the model gets
its result and both messages, and answers. All of it is one run.

## Files

- `live-01-session.display_watch.request.json`, `live-02-watch-notice.json`,
  `live-03-watch-notice.json`: a watch during the turn. The chat's live view
  is `plain`. It has the first words (`step-1`), the call from `running` to
  `answered`, the last answer (`step-5`), and one `display_end`. The two
  messages have no live frames; they arrive as rows.
- `page.json`, `page.request.json`: the newest page after the turn. The
  person's message is the row `step-3`: `role: "user"`, `clientMessageId`
  `app-message-1`, and no `sentBy`, so it's the person's own, and the app takes
  it from its list of waiting messages by that id. The reminder is the row
  `step-4`, with `notice: {"sender": "magic-context", "deliveredAs": "steer"}`,
  so it isn't drawn as the person's words. `turnEnds` names only `step-5`: the
  reply before the call doesn't end the turn.
- `page-simple.json`, `page-simple.request.json`: the same page in the Simple
  view, with the person's message and the last answer.

A message that comes during the last answer finds no later step to join. The
turn ends without it, it stays in the chat's list of waiting messages, and
then starts a turn of its own.

Each `.json` file is the response body, and each `.request.json` file is the
request. `@RING@` stands for the live view's ring id, which is new on every run.
`SHA256SUMS` covers every file but this README.
