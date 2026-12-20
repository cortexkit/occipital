# phone-reader-aft-read-side-v2

This set replaces `phone-reader-aft-read-side-v1`, which stays frozen. AFT's
re-recording words folded lines by what happened ("Tried to stop", "Listed 2
folders", "Read 2 issues"): seven of its views (`bash_kill`, `read`,
`outline` and `zoom`) move from template revision 1 to 2 with new summary
words, and the `outline-files` call's record now says it listed a folder.
Only `02-views` and `03-records` differ from v1; the page and every template
are byte-identical. Each new view replaces the revision-1 view Chat Views
keeps for its pin, since its record schema and reads are unchanged.

AFT's read-side tool views as the apps read them from Chat Views: the cards for
`read`, `grep`, `search`, `glob`, `outline`, `zoom` and the background command
tools `bash_status`, `bash_watch` and `bash_kill`.

Served by Chat Views' real handlers from AFT's own recording
(`crates/occipital-module/tests/data/aft-provider-views-read-side-v1/`, copied
byte for byte from AFT's re-recording whose SHA256SUMS digest starts
`de8312388328c876`, every name synthetic). It holds AFT's `tool.views` answers
for 13 tool versions and one recorded call per case, 32 in all, with the
records AFT writes for each. Each view goes through the checks a
fetched view passes, and each record through Chat Views' real `display.write`.
The chat holds the person's message and, for each case, the call and its
result. Each call's key is its case name, such as `bash-status-exit-0`.

- `01-page`: the newest page. Each call is a tool part with its `callKey` and
  `schemaPin`.
- `02-views`: `display.views` for all 13 pins AFT serves. The page names 9 of
  them; the other 4, versions of `bash_watch`, `outline`, `read` and `zoom`,
  have no recorded call. Each is served with its row and page templates, record
  schema, template revision, summary words and reads, from writer `aft`.
- `03-records`: `session.tool_records` for the 32 call keys: each call's
  `record`, `completion` where AFT wrote one (`read-not-allowed`, held for
  consent), and `detail: false`, since AFT writes no details for these tools.
- `04-template-<tool>-<slot>-1`: `display.template` for each of the 18 row and
  page templates the views name by digest, once each, named after the first
  tool and slot that use it (a pin's two versions of a tool can share one).

Chat Views' test also draws each call's row and page with the language library
and checks that the row draws the title, second part and right end AFT's case
names. These designs reach the apps when AFT ships them. Until then, a live
chat keeps the designs AFT serves today. Each request is beside its reply as
`<name>.request.json`; `SHA256SUMS` covers every file but this README.
