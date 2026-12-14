# phone-reader-tool-display-v11

This set replaces `phone-reader-tool-display-v10`. The tool catalog changed in
place: a call's row now starts with a `ToolHeader` and holds at most one block
after it, and shows no time; a page cuts no text and holds at most one
`OpenItem`; five icon names for `ToolHeader`'s `icon` (`checklist`, `worker`,
`reader`, `stamp`, `memory`) and twelve page-only parts were added. So its
digest is now
`sha256:ec7d53365fa0d805076e5d8b4e73a09f62b9368395459a1c4ebbc2f44bec4296`, and
v10's (`sha256:fca1248f…`) is no longer accepted. The sample rows now start
with a `ToolHeader`, as the rule needs, which changes their template digests
in `02-views` and `03-views-held` and the row template in `04-template`. The
held command's completion is now written while the watch is open, so
`05-records` holds its record alone, `12` and `13` show the completion
arriving, and `14` and `15` show its detail arriving after it. The README also
says now that a call gains members after it is first served. Every other file
is v10's bytes.

How an app reads what tool providers wrote for a chat's calls, so it can draw
each call's row and page from the provider's templates.

An earlier change, recorded here for its history: v7 replaced
`phone-reader-tool-display-v6`. The tool catalog changed in
place: `ToolHeader` gained `failed` (the icon in the danger tone, using no
width), `ToolText` gained `width="natural"`, `OpenItem` takes `shell:` ids,
and `Diff` puts gaps only between the hunks it draws. Its digest is now
`sha256:6e3239281ade150b0935a2ca239ead0f7f922ab0fdeeffc470a19fc0fbf3ddb0`, a
digest since replaced (the current one is in the first paragraph). Until the
apps' first release the catalog changes in place with no aliases, so a view
whose template names an earlier digest draws its calls as plain chips.

## The page

A `type: "tool"` part may carry four more members. Each is present only when the
runner serves the call's identity (`call_identity`):

- `callKey`: the key the provider's records for the call are filed under.
- `schemaPin`: the tool version whose view draws the call.
- `input`: the call's arguments as an object, for the row template, kept within
  2,048 bytes of compact JSON. When they don't fit, every string longer than
  one length cap, the same cap for all of the call's strings, is cut on a
  character boundary and ends with `…`. The cap is the largest one that makes
  the whole fit. An exact read (`messageOrdinal`) carries the whole arguments.
- `inputTruncatedFields`: the JSON Pointer of each string cut in `input`, in
  member order. Empty when nothing was cut.

A call whose arguments aren't an object, or can't fit even with every string
cut, has no `input` and draws as the plain chip. Without `schemaPin` the call
always draws as the plain chip. Display data never goes inside a page, so a
provider's write never changes a page's `version`.

## The operations

Every operation is a read, admitted like `session.transcript_page`. Each reply
is `{"result": …}`; a refusal is `{code, message, detail?}`.

- `display.views {pins, held?}`: at most 64 pins. Each pin's answer is one of:
  - a view: `{provider, recordSchema, reads, templateRevision, row?, page?}`.
    `row` and `page` are template digests, present only for templates that
    pass Occipital's checks. Keep a view by pin and `templateRevision`.
  - `"unknown"`: the provider has no view for this pin, or more than one
    module claims it. Draw the plain chip.
  - `"unavailable"`: not fetched yet. Draw the plain chip, keep nothing, and
    ask again on the chat's next fresh draw.

  `held` maps a pin to the revision the app holds. A pin held at the kept
  revision or a higher one is left out of the answer.
- `display.template {digest}`: the template document in its canonical form.
  Hash its canonical JSON and compare with the digest before use. Keep it by
  digest for good. A digest no kept view has is refused `not_found`.
- `session.tool_records {session, harness?, callKeys}`: at most 100 call keys.
  `calls` maps each call that has display data to
  `{record?, completion?, detail}`, where `detail` says whether a detail can be
  read. A call with nothing is left out. A record, completion or detail never
  changes once served, but a call gains members later: a `held` record comes
  before its completion, and a detail can come after the record. So read a
  call again when the watch names it, not only when it was absent.
  `loadingWindowMs`: show an absent call as loading while
  `now - finishedAtMs` is under it, and as not kept after that.
- `session.tool_detail {session, harness?, callKey}`: `{detail}`, or `{}` when
  the call has none. Read it when the person opens the call.
- `session.tool_records_watch {session, harness?}`: a watch. Its notices carry
  no data:
  - the first notice, `{"callKeys": []}`, says the watch is listening. Read
    the shown calls' records after it, and nothing written meanwhile is
    missed;
  - `{"callKeys": [...]}` names calls of the session that got new data. Read
    those calls again;
  - `{"pins": [...]}` names pins with a newer template revision. Ask
    `display.views` for them before the chat's next fresh draw.

  When the watch ends, reopen it and read the shown calls again.

A write joins a call only through a view its own provider serves for the pin
the runner stored for the call. A call two providers could join shows neither.

## Where the files come from

Occipital's app reader served these replies at the commit that adds this
folder, through the same serving path a phone's route takes. The session is a
test session on the OpenCode 2 runner (harness `opencode2`) with four calls,
served with their keys and pins. The display store holds the views and writes a
provider would have sent, so the bytes are fixed. The pins' digests are a
repeated hex digit. Each `.json` file is the whole response body or watch
notice, and each `.request.json` file is the request's `{method, params}`. The
test `app_reader::broca::tests::tool_display_samples` in `occipital-module`
serves every request again and fails if a reply's bytes change, so a reader
change that alters them needs a new sample set, never an edit to this one.

## Cases

| Files | What it shows |
| --- | --- |
| `01-page-with-call-keys` | The page: four calls, each with `callKey` and `schemaPin`. The `bash` command is too long for a row, so `input.command` is cut and `inputTruncatedFields` is `["/command"]`. The other inputs are whole. |
| `02-views` | `bash`: a view at revision 1 with a row and a page. `edit`: a view at revision 0. `read`: `"unknown"`, since its provider has no view. `new`: `"unavailable"`, not fetched yet. `twice`: `"unknown"`, since two modules claim it. |
| `03-views-held` | `bash` held at revision 1 is left out; `edit` is answered. |
| `04-template` | The `bash` row template by the digest `02` gave. |
| `05-records` | `ck_ls`: a `held` record, its completion not written yet. `ck_edit`: a record, with a detail to read. `ck_read` (no view), `ck_two` (two providers) and `ck_missing` (unknown call) are left out. Another module's write for `ck_ls`, from a module with no view of its pin, is ignored. |
| `06-detail` | The `edit` call's detail: a diff. |
| `07-records-watch-open` | The watch's first notice. |
| `08-records-watch-hint` | A provider wrote for `ck_read`, so the watch names it. Writes for a call this session's pages never carried, and for the same key under another runner, aren't named. |
| `09-records-watch-pins` | A newer template revision was kept for the `bash` pin. |
| `10-views-too-many-pins` | 65 pins: refused `invalid_params`, naming `pins`. |
| `11-template-not-found` | A digest no kept view has: refused `not_found`. |
| `12-records-watch-completion` | The held command's completion was stored, so the watch names `ck_ls`. It names the call only after the write has committed. |
| `13-records-after-completion` | Read again: `ck_ls` has its `held` record and its completion, and `detail` is still false. |
| `14-records-watch-detail` | The command's detail was stored after its completion, so the watch names `ck_ls` again. |
| `15-records-after-detail` | Read again: `ck_ls` now has `detail: true`. Read the detail with `session.tool_detail`. |
