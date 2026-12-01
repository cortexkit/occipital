# Retry countdown reader samples

Recorded on Linux by `capture_run_awaits_retry_reasons_from_http_transport` in
`broca-module`, using its in-memory session store actor and the real session
loop and HTTP retry transport. The loopback provider returns one error, then
a successful streaming response. It uses no credentials or real accounts;
the session name (`s1`), run ID (`r1`), model and response text are synthetic.

The provider's `Retry-After-Ms` header fixes the wait length without jitter.
The test holds Tokio's clock still while it reads the actor and receives the
first display frame, then advances the clock through the backoff and receives
the clear. `since_ms` and `next_ms` are the original Unix epoch timestamps
written by the transport, not rewritten fixture times.

| Case | First response | Header delay | Retry reason |
| --- | --- | ---: | --- |
| `rate-limited` | HTTP 429, no quota wall | 4000 ms | `rate_limited` |
| `server-busy` | HTTP 503 | 4000 ms | `server_busy` |
| `provider-retry` | HTTP 500 | 4000 ms | `provider_retry` |
| `short-wait` | HTTP 500 | 1500 ms | `provider_retry` |

All waits have `party: "runner"` and `attempt: 2`. `short-wait` is above
broca's 1 s display threshold but below the apps' 2 s threshold. The
recorded `awaits` fields match across the two reads and the start frame:

| Case | `since_ms` | `next_ms` | `message.text` |
| --- | ---: | ---: | --- |
| `rate-limited` | 1796123631972 | 1796123635972 | `Synthetic rate-limited response` |
| `server-busy` | 1796123631981 | 1796123635981 | `Synthetic server-busy response` |
| `provider-retry` | 1796123631989 | 1796123635989 | `Synthetic provider-retry response` |
| `short-wait` | 1796123631998 | 1796123633498 | `Synthetic short-wait response` |

Unlike the earlier `retry.after.*` wait, each of these waits includes a
`message` object with `from: "provider"`. The real transport extracts its
text from the synthetic response's `error.message`.

| File suffix | Location of `awaits` |
| --- | --- |
| `.run.status.json` | `awaits` at the root |
| `.session.head.json` | `last_run_state.awaits` |
| `.subscribe.display.run_status.json` | `event.awaits`, with `event.type` equal to `run_status` |
| `.subscribe.display.cleared.json` | `event.awaits` is omitted; the frame is still `run_status` |

The clear keeps `run_id: "r1"` and `state: "active"` but omits both
`reason` and `awaits`; it does not mean the run has finished. The
`run.status` samples also carry the live step's `phase: "retrying"`.

The actor readers use the same JSON capture helper as the earlier
`retry.after.*` samples. The display files run the received events through
`broca_wire::encode_live_subscribe_display`, with sample sequence numbers 4
and 5 as in the earlier capture. The JSON files are the serializer bytes
without trailing newlines; `SHA256SUMS` covers all 16 JSON files.

To record a fresh set from the repository root:

```sh
nice -n 10 env CARGO_INCREMENTAL=0 BROCA_RUN_AWAITS_SAMPLE_DIR="$PWD/.cortexkit/internal-docs/samples/retry-reasons-1201" \
  cargo nextest run --locked -p broca-module \
  -E 'test(=store_actor::awaits_tests::retry_samples::capture_run_awaits_retry_reasons_from_http_transport)'
```

A fresh capture has new timestamps and store identities. To regenerate its
manifest, run `LC_ALL=C shasum -a 256 *.json > SHA256SUMS` from this directory.
