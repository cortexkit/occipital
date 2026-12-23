# chat-list-draft-2

A draft: names can still change. Synthetic throughout. Written by `app_reader/broca/tests/chat_list_samples.rs` from the module's own answers; versions are counted from 1.

| File | What it shows |
| --- | --- |
| `every-kind.json` | `session.chat_read` of a chat with every kind of entry: the person's messages (one with a picture), a reply, a wake, a host's note, thinking, `say`, a filed ask, a failed call, an answer to an ask, what a voice call handed over, a step without words, a reply of a stand-in model (`content.step.modelFallback`), one that can't be read, and a module's message. |
| `every-kind-simple.json` | The same chat with `view: "simple"`. |
| `waiting.json` | A message that waits because the runner is away, with its words. |
| `chat-states.json` | The content of the entry `chat`: working, done, stopped by an error, waiting for the provider, taking in its history, and a host nobody hears from. |
