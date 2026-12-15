# phone-reader-view-summary-v1

A view's `summary`, served by `display.views`, and two calls whose start
record and then record decide the words the apps show for them. Served
through Occipital's real handlers. Recorded by
`crates/occipital-module/src/app_reader/broca/tests/tool_summary_samples.rs`.

The provider and its view are made up for this set (writer `example`, tool
`command`), because no live provider declares a summary yet. Everything else
takes Occipital's real path: the view is fetched and checked like any
provider's, and the start records and the record go through `display.write`.

## What an app does with it

- `display.views` serves a view's `summary` (the member the runner contract
  crate `cortexkit-role-tool-provider` added in 0.15.35) as written, beside `recordSchema`, and only when the view declares one. Here it
  has two cases: a read names its files, and anything else is a command named
  by its title.
- `session.tool_records` serves a call's start record as `start` while the call
  has no record. Once the record joins, it serves `record` and never `start`
  again.
- The app works out a call's words with the library's `call_words` (C
  `occ_chat_call_words`, Swift wrapper) from the tool's name, the view's
  `summary`, and the call's `record` and `start`. The record decides when it
  is there. A running call's words come from its start record.

## The chat

The person asks to look at the lexer and build. `call-read` (`cat
src/lexer.rs`) has finished; `call-build` (`cargo build`) is still running.

## Files

Each sample is a request and its reply (`NN-name.request.json`,
`NN-name.json`), except `05-words.json`.

| File | What it shows |
| --- | --- |
| `01-page` | The newest page. Both tool parts carry `callKey` and `schemaPin`. |
| `02-views` | The view, with its `summary` beside `recordSchema`. |
| `03-records-started` | Both calls running: each is served its start record as `start`. |
| `04-records-one-ended` | The read's record arrived: it is served `record` and no `start`. The build is still served its `start`. |
| `05-words.json` | The words `call_words` gives each call from `03` and from `04`. The read's words name one file while it runs, and two files once its record names both (`same`, and `whatMore: 1`). The build's words come from its start record's title. |

`SHA256SUMS` lists the digest of every file above; this README is not in it.
