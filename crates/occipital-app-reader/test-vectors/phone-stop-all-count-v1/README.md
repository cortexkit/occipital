# Stop everything: counts and retries

Chat Views served these `session.stop_all` requests with recorded Model Runner replies.

- `01-count`: `more` is the number of items the provider omitted, not a flag.
- `02-retry`: the turn did not end in time. No provider was asked. The app can retry the same request on the same installation. A new press uses a new request id.
