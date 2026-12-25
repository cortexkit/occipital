# chat-list-changed-by-v1

A chat whose person allowed two installed modules to change their messages before the model gets them, as the chat list tells it. Model Runner recorded its own answers with invented modules, numbers and words; what stands here is this module's own answer to them. Written by `app_reader/broca/tests/changed_by.rs`. Versions are counted from 1 and every answer's `atMs` is the same.

`full.json` and `simple.json` are two answers of `session.chat_read` for the same chat, one for each view.

What an app reads from them:

- **`changedBy` stands in the `content` of the person's message,** with the modules' ids in the order they changed it: `["hide-phones"]` on `app-one`, `["hide-phones", "translate"]` on `app-two`. A message that nobody changed, `app-none`, has no such member.
- **`text` is the changed text,** the one the model got. What the person wrote before is kept nowhere, so an app that still holds the sent words must not show them in its place.
- **The ids are the modules' own.** An app shows the module's name, and the id when it knows none.
- **Only a message of the person's has it.** The replies don't, though they answer a changed message.
