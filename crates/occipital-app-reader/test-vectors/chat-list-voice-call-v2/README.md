# chat-list-voice-call-v2

A finished voice call with the Fonso, as an entry of the chat list. The calls are Voice and Media's own recordings with invented words; the chat around them is synthetic. Written by `app_reader/broca/tests/chat_list_samples.rs` from the module's own answers. Versions are counted from 1 and `atMs` is always the same.

`full.json` and `simple.json` are the answers of `session.chat_read` for the same chat in both views. It holds a message a call handed the Fonso (`m2`, with the record Voice and Media writes right before it sends such a message; the first version of this set lacked it), that call once it had ended (`m4`), and a second call that handed over nothing (`m6`).

## The message that was handed over

Its `kind` is `handOff`. `content.noticeRecord` has the view `nv1:colliculus:hand_off:1`, and its `data.said` holds the person's own words. The message's `text` puts them into a sentence for the Fonso.

## The call

- Its `kind` is `voiceCall`. It stands where the call ended, in both views.
- `content.noticeRecord` is the record Voice and Media wrote, with the view `nv1:colliculus:call:1`. Its `data` says when the call began and how long it was, whether the camera was on (absent when nobody knows), and what was said, line by line. `omitted_lines` counts the lines missing at the beginning. With no `lines` at all, what was said was not kept.
- `content.passedOn` holds the ids of the `handOff` entries this call handed the Fonso, in their order. One that Chat Views hasn't read yet is left out, so it can be shorter than the record's own `passed_on`, which names sends.
- It has no `text`: the stored message repeats the call's words for the Fonso.

A call whose record is missing stays what it was before: a `handOff` entry with the message's text. An app that doesn't know the kind reads it as `other`.
