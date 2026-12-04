# phone-attachments-v3

How many bytes the files of one message may take together, as a phone sees it.
Each case is one request on a paired phone's route and the reply the phone
receives. `phone-attachments-v2` still holds the counts and the image bounds;
this set adds one limit beside them and changes none of v2's bytes.

`session.details`, asked with `attachmentLimits: true`, reports in
`attachments`:

- `filesBytes`: the most bytes the message's other files (the ones `maxFiles`
  counts: every file whose mime doesn't start with `image/`) may take
  together. It is the model catalog's `limit.document_bytes_per_request` for
  the session's model, and it is left out when the catalog doesn't know it,
  which means unknown, never unlimited. Images don't count toward it: the
  catalog states it for documents, and the providers don't say whether images
  count.

The catalog states the budget for a whole request, earlier messages included,
which neither an app nor Occipital can count, so it is held per message.

A send is held to the same limit whether or not the app asked for it. Its other
files' sizes are added up over the finished uploads its `parts` name, before
anything is copied to the runner. Over the budget, the send is refused
`files_too_large`; nothing is sent, and its `detail` carries `filesBytes` and
the send's own `bytes`. The files can go in separate messages. A send with too
many files is refused `too_many_files` first, as in v2. Files placed in the
project are named in the message text, not in `parts`, so they don't count.

The cases, in the order they were served:

1. `01-details-with-budget`: `openai/gpt-6.2-sol`, whose catalog row states a
   budget of 50,000,000 bytes (the model catalog's own reply). Its row states no
   image count or bounds, and this runner states none, so the counts are the
   fallback 4 and no image bound is reported.
2. `02-send-within-budget`: two small PDFs, accepted.
3. `refusal-files_too_large`: two PDFs of 25,000,001 bytes each and one photo.
   The PDFs take 50,000,002 bytes, two over the budget; the photo doesn't count.
   Refused.
4. `03-details-without-budget`: `anthropic/claude-opus-5-5`, whose catalog row
   states no budget: no `filesBytes`. The send of case 2 is still listed in
   `queuedSends`, because the test runner never reports it stored.
5. `04-send-without-budget`: the same two 25,000,001-byte PDFs to that model,
   accepted, since no budget is known.

`<name>.json` is the whole response body: `{"result": …}`, or the refusal
`{code, message, detail}`. `<name>.request.json` is the request's
`{method, params}`. A refusal's `message` is Occipital's wording; read the
`code`. The uploads themselves are made outside the set, as
`phone-uploads-prompt-v2` samples them. The test
`app_reader::send::tests::prompt::attachments_samples::the_file_budget_samples_are_what_the_reader_serves`
in `occipital-module` serves every request again and fails if a reply's bytes
change. `SHA256SUMS` lists every file but this README.
