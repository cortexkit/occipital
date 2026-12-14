# chat-fold-v1

What cortexkit-occipital-lang's `chat` module answers, for the apps to replay
through its C interface (`occ_chat_*`) or Swift wrappers. Every row is
synthetic, in the shape Chat Views serves.

`cases.json` holds three lists:

- `items`: `{name, about, row, facts, items}`. `occ_chat_items(row, facts)`
  answers `items`.
- `words`: `{name, about, request, words}`. `occ_chat_call_words(request)`
  answers `words`.
- `folds`: `{name, about, settings, steps}`. Make a fold with
  `occ_chat_fold_new(settings)`, where `settings` names a level of the table
  (`occ_chat_levels`) and is that level's kinds and stretch policy; then for
  each step, `occ_chat_fold_update(fold, step.change)` answers `step.update`.
  An app replaying a step replaces its entries from `update.from` with
  `update.entries`, and moves the person's open or shut choice for each
  stretch in `update.renamed`.
- `quotes`: `{name, about, messages, hidden}`. `hidden_quotes(messages)`
  (Rust only; the apps apply the same rule) answers `hidden`.

The fold cases cover what both apps found: a hidden item between two
stretches, a stretch of commentary alone, the person's queued message, a
stored answer followed by reasoning, a running call at the edge of the rows
an app holds, the bare closing word, things named and unnamed counted
together, a live block becoming its stored part, a Pi reply renamed while its
stretch is open, an older page joining the first stretch, and a late start
record changing a call's kind after the fold was rebuilt.
