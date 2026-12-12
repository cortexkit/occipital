# Persistent reasoning runs, v1

What the apps receive for GPT-6.3 Astra persistent-reasoning runs on Model Runner (runner contract 0.10.23). Model Runner recorded them through its real producer with synthetic identities, and they are copied unchanged into `occipital-module/tests/data/broca-persistent-reasoning-v1.2/`. Each case is served through Chat Views' handlers.

- `api_deadline-*`: an API-key run whose reasoning deadline passed. The run ends `state: "error"` with `lastRun.error` `{class: "permanent", providerCode: "reasoning_deadline"}`, and its partial reply ("Partial findings so far") stays on the page. The model's deadline and clock items are stored in the provider's own format (`provider_item`) and are never drawn: the page shows no part for them, not even a placeholder, and the `work` call after them keeps its stored position (`partIndex` 3).
- `chatgpt-*`: a ChatGPT sign-in run whose runner-owned `clock.curr_time` and `clock.sleep` calls are ordinary tool calls with their results. They run in the order the model asked for them, so the live tool frames start them in the same order the page stores them (`clock.curr_time` first). The run ends `completed`.
- `chatgpt_sleeping-*`: the same kind of run caught while `clock.sleep` runs. The watch attaches then, so it gets the runner's baseline: `clock.curr_time` running and answered, `clock.sleep` running. The runner's `display_reset` that ends the baseline becomes a `display_gap`, after which Chat Views sends the still-running `clock.sleep` again; an app matches it by `callId`. The page holds both calls, `clock.sleep` with no result yet, and `lastRun` is `state: "active"`, with no pause and no wait.

| Files | What they show |
| --- | --- |
| `<case>-01-session.display_watch.request.json` | The watch request, asking for tool and message frames. |
| `<case>-02…-watch-notice.json` | Each notice the watch sent, in order. A finished run's watch opens on an empty chat and sees the whole run. |
| `<case>-page.json` | `session.transcript_page` at the case's moment: once the run ended, or mid-sleep. |
| `<case>-details.json` | `session.details` at the same moment, with `lastRun`. |

`SHA256SUMS` lists every file but this README.
