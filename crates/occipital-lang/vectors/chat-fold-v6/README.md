# chat-fold-v6

What cortexkit-occipital-lang's `chat` module answers, for the apps to replay
through its C interface (`occ_chat_*`) or Swift wrappers. Every row is
synthetic, in the shape Chat Views serves.

This set is `chat-fold-v5` with one change. v1 to v5 stay published at
their tags but no longer read as this library answers.

- A row that speaks in text shows every text block at every level. A row
  speaks in text when its `replyMethod` is `text`, wherever it sits in its
  turn, so nothing waits for `turnFinal`. Each of its text parts with words
  is `final`, between calls as at the end, and a block with no words makes
  no item. A row with no `replyMethod` (older history) speaks in text only
  when the app marked it `turnFinal` and `turnSaid` is `false`, and then all
  its text parts with words are `final`. A row written under `say`, and an
  older row whose way of answering isn't known, keep their text as
  commentary. v5 made only the last text part of a turn's last row `final`.
- New cases: `items` adds `text-mid-turn`, `text-whitespace-only` and
  `unknown-mid-turn`, and `final-text-before-a-call` and
  `final-unknown-no-say` now answer `final` for every text part. `folds`
  adds one turn (words, a call, words, a call, words, a closing line)
  written under `text` and under `say`, at each of the four levels
  (`text-mode-*`, `say-mode-*`), the same turn with no method and
  `turnSaid: false` (`no-method-turn-said-false`), and live words standing
  as they stream (`text-mode-live`).

The v5 rules stay: `facts` carries `turnSaid`, the row's entry in Chat
Views' `turnSaid` map, absent while undecided. Notes with no work beside
them stand in place with no heading where commentary shows. Under
`stretches: hidden`, each kind the settings show stands where it happened,
as if Group were off.

When Chat Views names a held row in `turnEnds` or `turnSaid` for the first
time, an empty `matched` claim answer included, the app rebuilds that row's
items and sends them in `Change.messages`.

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

A call's item id is its call key, which a runner never repeats, so the fold
expects no two calls with one key. A part's item id is its message id and its
place (`#<order>`, or `#k<part key>` when the runner orders nothing).
