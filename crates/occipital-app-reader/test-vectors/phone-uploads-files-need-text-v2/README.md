# Files with no text, v2

This set replaces `phone-uploads-files-need-text-v1`, which stays published unchanged. `upload.begin` replies now also carry `placement_checks_folder: true`: a placement reads the chat's project folder again and refuses (`destination_unsafe`, `detail.cause: "project_folder_changed"`) when the project left the folder recorded at begin. `phone-uploads-folder-check-v1` shows those cases. A prompt upload's `upload.finish` reply also carries `expires_at`, when it expires unless a send carries it first.

Each numbered `.request.json` is served through the app reader on a paired phone's route; the matching `.json` is the reply the app receives. The runner, the session and the files are synthetic, and the pieces of each file are sent outside this set.

A runner that doesn't store a message of files alone (it doesn't declare `media_only_send`) refuses a send naming files with empty text. The refusal has its own code, `files_need_text`, so an app can tell it from a request it built wrong, which stays `invalid_request`.

| Files | What they show |
| --- | --- |
| 01 | Nothing is held about the session yet, so the begin reply carries no `media_only`: whether a message of files alone is stored is unknown. The photo's `destination` is `prompt`. |
| 02 | The app sends the photo with empty text. The runner stores no such message, so the send is refused at once with `files_need_text`. Nothing reached the runner. |
| 03 | The same kind of send while the runner can't say whether it takes files: it is held (`held: true`). |
| 04 | Once the runner answers, the held message is given up: `session.details` lists it in `queuedSends` as `unsent` with `reason: "files_need_text"`. It is never sent again, and nothing reached the runner. |
| 05 | The control: a request with a malformed file part is refused `invalid_request`, as before. |

`SHA256SUMS` lists every file but this README.
