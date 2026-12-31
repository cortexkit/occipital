# A rejected effort level

Each file contains the `lastRun` part of the chat entry as an open watch sees it (`live`) and as a new reader sees it (`reopened`). The test uses the recorded run state, error, causes and model from `thalamus-effort-unavailable-v1` with a synthetic chat and `run_finished` notification.

`confirmed.json` names the four rejected IDs in `lastRun.error.detail`. `missing.json` keeps the generic failure. Neither tells an app that the message can be sent again safely.
