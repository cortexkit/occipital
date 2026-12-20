# A placement checks the chat's project folder again, v1

Each numbered `.request.json` is served through the app reader on a paired
phone's route; the matching `.json` is the reply the app receives. The runner,
the session and the files are synthetic. The project's temporary folder is
written as `/path/to/project`. The pieces of each file are sent outside this
set.

A file the app may place later (after a folder it couldn't write in, or after a
refused send) is placed in the folder recorded at `upload.begin`. Before any
byte is written, each placement reads the chat's project folder again from
Agents and Projects. If the project moved to another folder since the begin,
the placement is refused for good and nothing is written, so a retried file
never lands in a folder the project left: `destination_unsafe` with
`detail.cause: "project_folder_changed"`. The app makes a new send instead. If
the folder can't be read, the placement writes nothing and may be tried again.
The upload stays whole either way, until it expires.

| Files | What they show |
| --- | --- |
| 01 | `upload.begin` for a file headed for the project folder. The reply carries `placement_checks_folder: true`: an app may offer to place this upload later. |
| 02 | `upload.finish` while Agents and Projects can't say where the chat's folder is: `provider_unavailable`, nothing written. |
| 03 | `upload.finish` after the project moved to another folder: `destination_unsafe` with `detail: {"cause": "project_folder_changed"}`, nothing written. |
| 04 | `upload.begin` for a picture headed for the prompt. |
| 05 | Its `upload.finish`: `{attachment_id, size, expires_at}`. `expires_at` is when it expires (24 hours after the finish) unless a send carries it first. |
| 06 | The send was refused, and the app places the picture with `upload.place` after the project moved: the same `project_folder_changed` refusal. |
| 07 | The same `upload.place` while the folder is the one recorded at begin: placed, with its `path`. |

`SHA256SUMS` covers every file but this README.
