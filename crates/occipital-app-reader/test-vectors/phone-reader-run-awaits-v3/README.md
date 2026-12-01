# phone-reader-run-awaits-v3

What a run waits on, as the apps read it, now with a runner's own retries for
the "Retrying in N s" countdown. Files `01` to `10` are
`phone-reader-run-awaits-v2`'s, byte for byte: its README explains every
member of `lastRun.awaits`. Files `11` to `22` add six retry cases recorded by
Broca, each read twice: as the chat's details, and as the notice a transcript
watch sends for a claim on the newest page.

Each `NN-*.request.json` is the app's request and `NN-*.json` the reply bytes it
receives, served through Occipital's real handlers. A retry case's run state is
Broca's recorded `session.head` reply: `broca-retry-reasons-1201`, recorded from
Broca's real session loop and HTTP retry transport against a loopback provider,
and `broca-run-awaits-1112`. All values are synthetic.

## A retry wait

```json
{"awaits":{"attempt":2,"message":{"from":"provider","text":"Synthetic rate-limited response"},"nextMs":1796123635972,"party":"runner","reason":"rate_limited","sinceMs":1796123631972},"reason":"rate_limited","runId":"r1","state":"active"}
```

The run stays `active`. `party: runner` says it moves by itself. `reason` is
`rate_limited` (HTTP 429 without a quota wall), `server_busy` (503 or 529) or
`provider_retry` (any other failure). The wait lasts `nextMs − sinceMs`;
count down from that length from when the reply arrives, since the phone's
and the computer's clocks may differ by seconds. `attempt` is the try that
comes next. `message` holds the provider's words: open it on tap only.

The watch notice carries the same `lastRun` at its top level. A runner sends a
`run_status` live event when a wait starts and when it clears, and Occipital
then re-reads the chat, so an open watch hears of both.

## The files

| Files | Shows |
|---|---|
| `01`-`10` | `phone-reader-run-awaits-v2`, unchanged. |
| `11-details-rate-limited`, `12-watch-rate-limited` | A retry after a 429: `rate_limited`, attempt 2, a 4 s wait. |
| `13-details-server-busy`, `14-watch-server-busy` | A retry after a 503: `server_busy`, attempt 2, a 4 s wait. |
| `15-details-provider-retry`, `16-watch-provider-retry` | A retry after a 500: `provider_retry`, attempt 2, a 4 s wait. |
| `17-details-short-wait`, `18-watch-short-wait` | A 1.5 s wait. Broca shows waits from 1 s, so it reaches the app; the apps draw no line under 2 s. |
| `19-details-retry-past-next`, `20-watch-retry-past-next` | A retry wait read after its next try was due: Broca leaves `nextMs` out, so there's nothing to count down. |
| `21-details-retry-cleared`, `22-watch-retry-cleared` | The run while no wait is open, as after the clear that precedes the next attempt: `active`, with no `awaits`. |

`SHA256SUMS` lists every file except this README.
