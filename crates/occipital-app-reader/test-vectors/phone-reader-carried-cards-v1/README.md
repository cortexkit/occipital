# phone-reader-carried-cards-v1

Tool cards in a chat that holds calls minted by two runners, as the apps read
them. Each reply is served through Chat Views' real request handling, so it is
byte for byte what an app receives.

The runner's answers are Third-Party Harnesses' synthetic Antigravity session
(`occipital-module/tests/data/thalamus-archived-cards-1221-v3/`, copied
unchanged, SHA256SUMS digest starting `5a551b1c0c5258bf`). Its third message
calls `echo` twice:

- `old-a`, minted by Third-Party Harnesses, the runner serving the chat,
  pinned to `echo` major 1.
- `old-b`, minted by Model Runner (`call_carrier: broca`), pinned to `echo`
  major 2.

Its sixth message calls the same two model ids (`a`, `b`) again: the first
keyed `old-a-reused` with no pin, the second with no key at all. Every call is
answered.

Everything about tool display here is synthetic. A stand-in provider,
`fixture-provider` (the module the recording dispatched the calls to),
serves a view for each pin through the checks a fetched view passes. Three
records are written through Chat Views' real `display.write`: one for `old-a`
under Third-Party Harnesses, one for `old-b` under Model Runner, and one for
`old-a-reused` that mustn't join, because the runner stored no pin for that
call.

| File | What it shows |
| --- | --- |
| `01-page` | The chat, asking for `acceptTurnEnds` and `acceptTurnSaid`. The first step's calls carry their keys and pins. `old-a-reused` carries its key and no `schemaPin`; the last call carries neither. The answers are Antigravity's empty `tool` rows, as in `phone-reader-antigravity-v4`. |
| `02-views` | The provider's views for both pins. |
| `03-records` | `old-a` and `old-b` each with their own record, from their own carrier. `old-a-reused` is left out though a record is stored under its key, and never gets `old-a`'s. The call with no key can't be asked about. |
| `04-template-row`, `05-template-page` | The two templates both views name, by digest. |

A call's identity is the runner that minted its key and the key. Chat Views
gives the apps the key alone as `callKey` and relies on each runner keeping
its keys unique across every session it serves. This set doesn't show two
runners minting the same key, which the runner contract leaves to the minting
runner to prevent.

`SHA256SUMS` covers every file but this README.
