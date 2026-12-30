# Waiting for sign-in

Each pair shows the same paused turn before and after the runner reopens the chat. All six have `lastRun.awaits.person.action: "sign_in"`. The API and gateway cases also carry `lastRun.awaits.person.cause: "key_refused"`. The wait belongs to this turn, not to other messages that are still queued.
