# phone-chat-take-back-v2

Taking back a message that still waits while the agent works, so the person can
edit or delete it: `session.chat_take_back {session, harness?, ids}`. `ids` are
the `clientMessageId`s of the messages. Each request is served through Chat
Views' own frame loop on a paired phone's route, against a test runner.
`NN-*.request.json` is what the app sends, `NN-*.json` the reply it gets.

- `01-chat`: two entries of the chat's list (`session.chat_read`). The message
  `c-1` waits, and the chat's own entry has `sender.takeBack: true`. Offer "Edit"
  and "Delete" on a waiting message only while it is there. Whether it is depends
  on the harness and can change while the chat is open. New since v1 is
  `sender.stopAll`, which `chat-list-stop-all-v1` explains.
- `02-gone`: the message never runs, and its entry is withdrawn on every watch.
- `03-asked-again`: the same request once more, as after a lost reply. It gets the
  same answer, also after a restart of Chat Views, for 48 hours.
- `04-its-send-comes-late`: a send that comes in after its message was taken back
  is refused `taken_back`, for good.
- `05-unavailable`: the harness can't be reached. The message certainly goes on
  waiting; the person can try again.
- `06-unsupported`: this harness can't take the message back. It goes on waiting.
- `07-unknown`: the harness was asked, and its answer got lost. Chat Views finds
  out by itself; then the entry is withdrawn, or it arrives in the chat. Until
  then nobody can say, so keep the words.
- `08-delivered`: too late, the agent has the message.

Treat a reason you don't know like `unknown`: keep the words, and go by the entry.
