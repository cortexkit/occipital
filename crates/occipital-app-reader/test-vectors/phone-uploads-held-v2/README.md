# Prompt files when the runner is slow or nothing is known yet, v2

This set replaces `phone-uploads-held-v1`, which stays published unchanged. `upload.begin` replies now also carry `placement_checks_folder: true`: a placement reads the chat's project folder again and refuses (`destination_unsafe`, `detail.cause: "project_folder_changed"`) when the project left the folder recorded at begin. `phone-uploads-folder-check-v1` shows those cases. A prompt upload's `upload.finish` reply also carries `expires_at`, when it expires unless a send carries it first.

Each numbered `.request.json` is served through the app reader on a paired phone's route; the matching `.json` is the reply the app receives. The runner, the session and the files are synthetic. The project's temporary folder is written as `/path/to/project`. The pieces of each file are sent outside this set.

`upload.begin` decides where a file goes from what Occipital already holds about the session (the runner's description and the model's input facts from earlier reads). It never asks the runner while the app waits. The file goes to the folder only when what is held says the runner or the model can't take it; with nothing held, it stays headed for the prompt. The send checks again before it copies the file to the runner.

| Files | What they show |
| --- | --- |
| 01 | Nothing is held about the session yet. The photo's `destination` is `prompt`, and the reply carries none of the model's facts (`media_only`, `max_image_bytes`, `max_image_dimension`). |
| 02 | Finishing it names the upload (`attachment_id`); nothing is placed in the project. |
| 03 | What is held says the model takes no `video/quicktime`, so the recording's `destination` is `folder`. |
| 04 | The send naming the photo, while the runner can't say whether it takes files: it is held (`held: true`), not refused. |
| 05 | `session.details` lists that send in `queuedSends` with `held` (`sinceMs`, `untilMs`). |
| 06 | The runner answered and Occipital sent the held message once. The app's repeat of the same `clientMessageId` is answered from that send (`duplicate: true`); it never runs twice. |
| 07 | A text file begun with nothing held also stays headed for the prompt. |
| 08 | A message with that text file and a photo, held the same way. |
| 09 | The runner then answered that it takes no files. The held message is listed `unsent` with `reason: "media_unsupported"` and is never sent again; nothing reached the runner. (The message from 04 stays `queued` while the runner still holds it.) The app does not place the files on its own. |
| 10, 11 | The person's retry: both files placed in the project (`upload.place`), each answering its path. |
| 12 | The retry sends the two paths as a new message, with a new `clientMessageId`. |
| 13 | A runner that answers at once that it takes no files refuses the send at once (`media_unsupported`), and the app places the file as before. |

`SHA256SUMS` lists every file but this README.
