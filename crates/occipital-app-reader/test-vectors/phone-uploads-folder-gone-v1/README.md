# A file for a project folder that isn't there any more, v1

Each numbered `.request.json` is served through the app reader on a paired
phone's route; the matching `.json` is the reply the app receives. The runner,
the session and the file are synthetic. The project's temporary folder is
written as `/path/to/project`.

The person moved or renamed the project's folder. Before this set, a file headed
for it was refused only at `upload.finish`, after its whole way here, or as
`provider_unavailable`, which apps retry.

| Files | What they show |
| --- | --- |
| 01 | `upload.begin` for a file that goes into the model's prompt. It needs no folder, so it begins as always. |
| 02 | `upload.begin` for a file headed for the folder: refused `destination_unsafe` with `detail: {"cause": "project_folder_missing", "path": "/path/to/project"}`. |

The refusal is final until the person chooses the project's folder again.
`SHA256SUMS` covers every file but this README.
