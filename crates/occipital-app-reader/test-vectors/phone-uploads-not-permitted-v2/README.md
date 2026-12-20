# A file the computer won't let Chat Views place, v2

This set replaces `phone-uploads-not-permitted-v1`, which stays published unchanged. `upload.begin` replies now also carry `placement_checks_folder: true`: a placement reads the chat's project folder again and refuses (`destination_unsafe`, `detail.cause: "project_folder_changed"`) when the project left the folder recorded at begin. `phone-uploads-folder-check-v1` shows those cases.

Each numbered `.request.json` is served through the app reader on a paired
phone's route; the matching `.json` is the reply the app receives. The runner,
the session and the file are synthetic. The project's temporary folder is
written as `/path/to/project`. The pieces of the file are sent outside this
set.

A file headed for the project folder is placed there when its upload
finishes. If the computer won't let Chat Views write in that folder, the
placement is refused for good. This happens when macOS guards the folder (such
as Desktop, Documents, Downloads or iCloud Drive) and the person hasn't allowed
Chat Views, or when the folder's permissions don't let this user write. Before
this set, that refusal came as `provider_unavailable`, which apps retry. Now it
is `destination_unsafe`, the final code apps already handle, with
`detail.cause` `not_permitted`. An app can then say that the computer's privacy
or folder settings block it. The upload stays whole, so the same upload
finishes once the folder may be written.

| Files | What they show |
| --- | --- |
| 01 | `upload.begin` for a screen recording. The model takes no video, so its `destination` is `folder`. |
| 02 | `upload.finish` while the project folder may not be written: refused `destination_unsafe` with `detail: {"cause": "not_permitted"}`. |
| 03 | The same `upload.finish` once the folder may be written: the file is placed, and the reply names its `path`. |

`SHA256SUMS` covers every file but this README.
