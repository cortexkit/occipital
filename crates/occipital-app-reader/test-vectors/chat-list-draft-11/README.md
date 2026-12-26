# chat-list-draft-11

A draft: names can still change. Synthetic throughout. Written by `app_reader/broca/tests/chat_list_samples.rs` from the module's own answers; versions are counted from 1.

| File | What it shows |
| --- | --- |
| `every-kind.json` | `session.chat_read` of a chat with every kind of entry: the person's messages (one with a picture), a reply, a wake, a host's note, thinking, `say`, a filed ask, a failed call, an answer to an ask, what a voice call handed over, a step without words, a reply of a stand-in model (`content.step.modelFallback`), one that can't be read, and a module's message. |
| `plain-text.json` | An agent without `say`: `content.final` on the closing words of a turn with no recorded reply method, and on every passage of one that recorded `text`. A notice that rode a call's result stands as an entry of its own (`content.rode` names the call). |
| `every-kind-simple.json` | The same chat with `view: "simple"`. |
| `several-in-one.json` | Two of the person's messages and a notice that the harness wrote into one stored message: three entries. |
| `waiting.json` | A message that waits because the runner is away, with its words. |
| `chat-states.json` | The content of the entry `chat`: working, done, stopped by an error, waiting for the provider, taking in its history, a host nobody hears from, and one that names everything at once (`everything-named`). |
