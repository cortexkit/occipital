# Persistent reasoning runs, v1

What the apps receive for two GPT-6.3 Astra persistent-reasoning runs on Model Runner (runner contract 0.10.23), recorded by Model Runner through its real producer with synthetic identities and copied unchanged into `occipital-module/tests/data/broca-persistent-reasoning-v1/`. Each run is served through Chat Views' handlers: a display watch open while the run streams (asking for tool and message frames), then the chat's page and details once the run ended.

- `api_deadline-*`: an API-key run whose reasoning deadline passed. The run ends `state: "error"` with `lastRun.error` `{class: "permanent", providerCode: "reasoning_deadline"}`, and its partial reply ("Partial findings so far") stays on the page. The model's deadline and clock items are stored in the provider's own format (`provider_item`) and are never drawn: the page shows no part for them, not even a placeholder, and the `work` call after them keeps its stored position (`partIndex` 3).
- `chatgpt-*`: a ChatGPT sign-in run whose runner-owned `clock.curr_time` and `clock.sleep` calls are ordinary tool calls with their results, as live tool frames and on the page. The run sleeping on `clock.sleep` stays active; there is no pause state for it. The recording ends after the run finished, so its `lastRun` is `completed`; the set has no moment while it sleeps. The live tool frames come in the order Model Runner sent them (`clock.sleep`'s first), while the page lists the calls in stored order (`clock.curr_time` first): live frames carry no position in the step today.

| Files | What they show |
| --- | --- |
| `<run>-01-session.display_watch.request.json` | The watch request. |
| `<run>-02…04-watch-notice.json` | Each notice the watch sent, in order: the opening `display_gap`, the run's tool frames, and its end. |
| `<run>-page.json` | `session.transcript_page` once the run ended. |
| `<run>-details.json` | `session.details` once the run ended, with `lastRun`. |

`SHA256SUMS` lists every file but this README.
