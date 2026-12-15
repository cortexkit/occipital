# phone-reader-search-views-v2

Service Connections' web and code search calls as Chat Views serves them to
the apps, from Service Connections' `plexus-tool-views-v2.1` recording
(`occipital-module/tests/data/plexus-tool-views-v2.1/`). Compared with
`phone-reader-search-views-v1`, web search has a new pin (its input takes
`resume_id` on its own), and the chat adds a search that waited on its
spending card and the resume call that ran it.

- **The transcript page** (`session.transcript_page`): one tool part per call,
  each with its `callKey` and `schemaPin`. A tool part's `input` is the call's
  input as stored. The resume call's input is only `{"resume_id": …}`, so it
  carries no query.
- **Views** (`display.views`): both search views at `template_revision` 2, each
  with the `summary` its writer served. Neither has a row or page template.
- **The search that waited** (`sample-web-card-pending`): its record ends
  `outcome: "error"` with `refusal: "spend_approval_pending"` and
  `retryable: true`, and names its query.
- **The resume** (`sample-web-card-resume`): while it runs it is served `start`
  with the stored query; once it ends it is served `record`, `success` with
  the same query.
- **Other running searches**: served `start` until their end record, then
  `record`, as in v1.

| File | What the app receives |
| --- | --- |
| `00-page.json` | The chat's newest page: the person's request and each call with its result |
| `01-views.json` | Both search views, each with its `summary` |
| `02-records-running.json` | Every call's record; the three running searches, the resume included, carry only `start` |
| `03-records-finished.json` | The same calls after the running searches wrote their end records: `record`, no `start` |

Each `NN-*.request.json` beside a file is the request that produced it. The
chat around the recorded records is made up: each call's tool part and result
come from the test, and the resume id `rsm_sample` is a stand-in, since
Service Connections' records don't carry it. Each write names the chat's
runner (Model Runner) in place of the stand-in it was recorded under.
`SHA256SUMS` lists every file but this README. Checked by
`occipital-module/src/app_reader/broca/tests/plexus_tool_views_v21_samples.rs`.
Chat Views' build after the tool-catalog window serves these.
