# chat-fold-v2

What cortexkit-occipital-lang's `chat` module answers, for the apps to replay
through its C interface (`occ_chat_*`) or Swift wrappers. Every row is
synthetic, in the shape Chat Views serves. This set is `chat-fold-v1` with
three fold cases added after v1's; v1 stays published unchanged.

`cases.json` holds four lists:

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
  stretch in `update.renamed`.
- `quotes`: `{name, about, messages, hidden}`. `hidden_quotes(messages)`
  (Rust only in this release; the apps apply the same rule) answers
  `hidden`.

The cases v2 adds:

- `apart-and-rides`: Work with commands set to show ungrouped. Calls and
  thinking a level shows ungrouped stand apart, and the ones next to each
  other share one `apart` entry (`apart:` and its first item's id), which
  ends the stretch before it. A ride is a notice that rode a call's result.
  The app makes it (`kind: "ride"`, `of`: its call's key) and puts it right
  after its call among its message's items. It follows its call: into the
  call's stretch, into its apart entry, or nowhere when the level hides the
  call; and only where the level shows rides.
- `settings-change`: the person picks Activity, then sets commands ungrouped
  again. Each change folds the whole chat again and answers from the first
  entry that changed, here position 1, after the person's message. At
  Activity the reads and commands join one stretch, and `renamed` moves the
  open or shut choice of the stretch that ended the chat to the joined one.
- `several-at-once`: one update with two messages' items, words for two
  calls, a queued message and the end of the agent's work, applied in the
  order `occipital.h` gives.

A call's item id is its call key, which a runner never repeats, so the fold
expects no two calls with one key. A part's item id is its message id and its
place (`#<order>`, or `#k<part key>` when the runner orders nothing).
