# phone-reader-search-views-v1

Service Connections' web and code search calls as Chat Views serves them to
the apps, from Service Connections' `plexus-tool-views-v2` recording
(`occipital-module/tests/data/plexus-tool-views-v2/`): its views, with summary
words, and its records, including a search still running.

- **Views** (`display.views`): both search views at `template_revision` 2. Each
  carries the `summary` its writer served, one `read` case whose `what` names
  the record's `query` label: "Searched the web" / "Searching the web" and
  "Searched code" / "Searching code".
- **A running search** (`session.tool_records`): while only its start record is
  written, the call is served `start` (the query alone, no outcome) and no
  `record`.
- **A finished search:** once its end record is written, the call is served
  `record` (query, provider, results, outcome and duration), and `start` is
  gone. A start record that arrives after the end record never replaces it.

| File | What the app receives |
| --- | --- |
| `01-views.json` | Both search views, each with its `summary` |
| `02-records-running.json` | Every recorded call's record; the two running web searches (`sample-web-running-success`, `sample-web-running-refused`) carry only `start` |
| `03-records-finished.json` | The same calls after the two running searches wrote their end records: `record`, no `start` |

Each `NN-*.request.json` beside a file is the request that produced it. Each
write names the chat's runner (`broca`) in place of the stand-in it was
recorded under. `SHA256SUMS` lists every file but this README. Checked by
`occipital-module/src/app_reader/broca/tests/plexus_tool_views_v2_samples.rs`.
Chat Views' build after the tool-catalog window serves these; the build live
before it can't read Service Connections' label views.
