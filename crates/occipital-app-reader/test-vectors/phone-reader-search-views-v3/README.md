# phone-reader-search-views-v3

Service Connections' web and code search calls as Chat Views serves them to
the apps, from Service Connections' recording tagged `plexus-tool-views-v2.3`
(plexus main `a8184f0c`), copied into Chat Views' test data. Compared with
`phone-reader-search-views-v2`, the code search tool is served as
**`github_code_search`** instead of `code_search`: in its calls' `tool` and
`schemaPin` (`tp1:github_code_search:3679ba1a…:2`), and in its view's record
schema name (`plexus.github_code_search`). Its schema digest, record fields
and summary are unchanged. One recorded duration differs (12 to 16 ms), from
the new recording. Every other byte is as in v2.

| File | What the app receives |
| --- | --- |
| `00-page.json` | The chat's newest page: the person's request and each call with its result |
| `01-views.json` | Both search views, each with its `summary` |
| `02-records-running.json` | Every call's record; the three running searches, the resume included, carry only `start` |
| `03-records-finished.json` | The same calls after the running searches wrote their end records: `record`, no `start` |

Each `NN-*.request.json` beside a file is the request that produced it. The
chat around the recorded records is made up, as in v2. A stored
`code_search` call stays as it was written. Chat Views passes each call's
stored tool name and pin through unchanged and adds no alias. Every file is
byte-identical to the pre-tag copy the apps checked. `SHA256SUMS` lists every
file but this README.
