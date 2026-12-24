# chat-list-voice-call-v1

A finished voice call with the agent, as an entry of the chat list. The calls are Voice and Media's own recordings with invented words; the chat around them is synthetic. Written by `app_reader/broca/tests/chat_list_samples.rs` from the module's own answers. Versions are counted from 1 and `atMs` is always the same.

`full.json` and `simple.json` are the answers of `session.chat_read` for the same chat in both views. It holds a message a call handed the agent (`m2`), that call once it had ended (`m4`), and a second call that handed over nothing (`m6`).

## The entry

- Its `kind` is `voiceCall`. It stands where the call ended, in both views.
- `content.noticeRecord` is the record Voice and Media wrote, with the view `nv1:colliculus:call:1`. Its `data` says when the call began and how long it was, whether the camera was on (absent when nobody knows), and what was said, line by line. `omitted_lines` counts the lines missing at the beginning. With no `lines` at all, what was said was not kept.
- `content.passedOn` holds the ids of the `handOff` entries this call handed the agent, in their order. One that Chat Views hasn't read yet is left out, so it can be shorter than the record's own `passed_on`, which names sends.
- It has no `text`: the stored message repeats the call's words for the agent.

A call whose record is missing stays what it was before: a `handOff` entry with the message's text. An app that doesn't know the kind reads it as `other`.
