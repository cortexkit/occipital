# Queued messages that could not start

Each file is a different chat's waiting-list entry before the list assigns its revision. The runner accepted the message but never delivered it.

`model-unknown` and `provider-not-signed-in` carry `start_refused` with the specific `runnerCode`. In `off`, the harness was switched off after the message was accepted. Only `cause: switched_off` identifies that case, not `provider_error` alone.
