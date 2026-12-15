# phone-reader-provider-views-v1

Two providers' real tool views on the current tool catalog (`91c70fc8`), with
the records, completions and details their calls write, as the apps get them
through Chat Views. Use it to check that each row and page draws.

Each provider's recording is its own, copied unchanged with its checksums
into Chat Views' test data:

- AFT's `aft-provider-views-91c70fc8-v3`: its `tool.views` answer for every
  pin it serves, its `tool.catalog` answer, and each call's `display.write`
  requests in order.
- Browser and Computer Use's `cerebellum-provider-views-v1`: its `tool.views`
  answers, and each record and completion as its `display.read` answers them,
  since that provider's records are pulled.

Every view goes through the checks a fetched view passes, and every record
through Chat Views' real `display.write`. One change was made to a recording:
Browser and Computer Use recorded its calls under a stand-in runner, and a
record names the runner that carried its call, so here it names the chat's
runner instead.

## The chat

A test chat on Model Runner holds the person's request, then one step per
call, each with its key and tool version (pin), and a result for each call
that ended.

- AFT: `bash` finished, failed, still running, and stopped; `edit`;
  Hashline `edit` as a move, a put, and a patch across two files; `write`;
  `read` of 30 lines; `apply_patch`. `read` has no view and writes nothing,
  so it draws as the plain pill.
- Browser and Computer Use: for `browser_use` and `computer_use` each, a
  finished call and one the person declined.

## Files

- `01-page`: the page, every call with its key and pin.
- `02-views`: every view the chat's calls name, plus AFT's three notice
  views (`nv1:aft:bash_finished:1`, `nv1:aft:bash_still_running:1`,
  `nv1:aft:bash_watch:1`), each with the digests of its row and page.
- `03-records`: every call's record, its completion when it has one, and
  whether it has a detail. The still-running `bash` call has no completion.
- `04-detail-<call>`: each call's detail, for the AFT calls that write one.
- `05-template-<tool>-<row|page>-<n>`: each row and page template, by digest,
  once. A template two views share is listed once, under the first: `write`'s
  row is `edit`'s, and the `bash_watch` notice's row is `bash_finished`'s.

A notice view's templates evaluate with the notice context (`notice: true`).
