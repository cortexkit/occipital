# A missing project folder

`direct.json` is the error from `session.enqueue_user_message`. The other
two files are independent `session.chat_read` results. The refused message
`c-1` has the reason `start_refused` and the cause `workdir_missing`.
Only `queued.json` names the folder. `without-path.json` tests the same
case with the optional path removed. Never infer a folder from the text.

The test uses Model Runner's `broca-folder-missing-v1` recordings for the
refusal and the end of the queued send. The chat and initial acceptance
are synthetic. This tests what reaches an app, not an actual folder rename.
