# chat-fold-v3

What cortexkit-occipital-lang's `chat` module answers, for the apps to replay
through its C interface (`occ_chat_*`) or Swift wrappers. Every row is
synthetic, in the shape Chat Views serves. This set is `chat-fold-v2` with
the cases below added; v1 and v2 stay published unchanged.

`cases.json` holds five lists:

- `items`: `{name, about, row, facts, items}`. `occ_chat_items(row, facts)`
  answers `items`.
- `words`: `{name, about, request, words}`. `occ_chat_call_words(request)`
  answers `words`.
- `folds`: `{name, about, level, settings, steps}`. Make a fold with
  `occ_chat_fold_new(settings)`; `level` names the level of the table
  (`occ_chat_levels`) the settings start from, and a case may change some
  of its kinds as the person can. Then for each step,
  `occ_chat_fold_update(fold, step.change)` answers `step.update`. An app
  replaying a step replaces its entries from `update.from` with
  `update.entries`, and moves the person's open or shut choice for each
  stretch in `update.renamed`, by the rule under `picks`.
- `quotes`: `{name, about, messages, hidden}`. `occ_chat_hidden_quotes`
  (Swift `Occipital.chatHiddenQuotes`) on `messages` answers `hidden`.
- `picks`: `{name, about, fold, step, before, picks, after}`: the open or
  shut choices the person made (`picks`, by stretch id) when the fold named
  by `fold` was at the entries `before` (the stretch ids it held), and the
  choices to keep after that fold's step `step`, whose `update.renamed` they
  follow. The fold holds no choices; the app moves them:

  1. A stretch whose id was a stretch before keeps the person's choice for
     it, if they made one.
  2. Otherwise it takes the choice of the first `renamed` entry naming it,
     which is the earliest stretch that joined it. When that stretch had no
     choice, the new one has none and shows as its level does, even when a
     later stretch that joined it had one.

  A stretch no entry names, and one gone from the chat, keeps no choice.

The cases v3 adds:

- `record-over-start` (words): a call holding both its start record and its
  record. The record decides the words.
- `merge-existing` (folds): Work with commands apart, then Activity: the
  later reads' stretch joins the first, whose id stays.
- `merge-new` (folds): the same chat without the person's message, then an
  older page and Activity in one change: an older read joins the front, so
  both reads' stretches join a new one, and `renamed` names it twice.
- `picks`: the three ways a choice moves under those merges.

A call's item id is its call key, which a runner never repeats, so the fold
expects no two calls with one key. A part's item id is its message id and its
place (`#<order>`, or `#k<part key>` when the runner orders nothing).
