# Stop everything: counts and retries

Chat Views served these app requests with recorded Model Runner replies.

- `01-count`: `more` counts omitted items.
- `02-retry`: the turn did not end in time. No provider was asked. The app can retry the same request on the same installation.
- `03-superseded`: a later turn began before the retry. The old request cannot stop it. A new press uses a new request id.
