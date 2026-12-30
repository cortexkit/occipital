# A chat during import

Replay `intake.json` on one watch in this order: `opened`, `waiting`, `finished`.
The first page stays in place while the runner loads older messages. The `chat`
entry has `content.historyIntake: "running"` even when activity is idle. A new
message appears below the page as waiting. The last notice brings the rest of
the history and a `chat` entry without `historyIntake`. The waiting message stays.

Synthetic runner, real Chat Views answers. The test `intake_keeps_the_first_page_until_the_end`
also checks a larger import without an end hint: the periodic head check catches
the end and the watch reopens once to show the newest page.
