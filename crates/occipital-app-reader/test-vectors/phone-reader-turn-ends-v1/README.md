# phone-reader-turn-ends-v1

Which messages ended their run, so the apps can find the text that finishes
a turn. A runner attributes each message to the run that produced it, and
marks the run's last message (`run.final`, llm-runner §6). While a run's end
isn't stored, its newest message isn't marked. When the end is stored, that
message is marked, and the chat's version doesn't move.

An app that sends `acceptTurnEnds: true` on `session.transcript_page` or
`session.transcript_watch` gets a top-level `turnEnds`: the ids of the
messages the answer covers that ended their run, oldest first. It sits beside
the rows, like `liveIDs`, so the rows, the version, what a claim compares and
`heldCopy` don't change.

## What an answer covers

- A page (newest, a page back, a positioned read): its rows.
- A claim answer, and a watch notice: its rows, plus every message it
  compared. That range starts at `vouchedFromMessageId`. A `diverged` answer
  without one starts at the claim's `heldFloorMessageId`. So a `matched`
  answer with no new rows still names a held message whose run just ended.
- `cursor_expired` and `outside_window` answers: the rows of their resync.

The list is complete for that range. Read it as additions: an end never moves
or disappears while the version holds, and the list says nothing about
messages outside its range. A run's end always changes `lastRun`, so a watch
always sends a notice when one is stored.

`turnEnds` is left out when no covered message is attributed to a run, as on
a runner that doesn't attribute them. Left out means unknown. `[]` means every
covered message is attributed and none ended its run.

## Files

The chat is on Model Runner, with pages of 4 messages. Run 1 is m1 and m2,
run 2 is m3 and m4, and run 3 starts at m5 and is still going.

- `01-page`: the newest page, m3 to m6. It names m4. m6 isn't an end yet.
- `02-page-back`: m1 and m2. It names m2.
- `03-page-without-opt-in`: the same page without `acceptTurnEnds`. There
  is no list.
- `04-watch-run-ended`: the app watches the page it holds. Run 3 ends, so m6
  is now marked. The notice is `matched` with no new rows, and names m4 and
  m6, which its claim covers from m3.
- `05-claim-missed-end-then-a-run`: an app that missed that notice claims
  after run 4 (m7 and m8) finished too. The answer is vouched from m5 and
  names m6 and m8. m4 is below the vouch, so the app keeps what it knew.
- `06-claim-diverged`: m8 changed in place, so the claim is `diverged`, with
  m8 in its resync. It names m6 and m8, from the claim's held floor m5.
- `07-claim-after-rewrite`: the history was rewritten. The version moved, and
  run 3 now ends at m7, stored after m6. The claim at the old version gets a
  fresh page, m4 to m7, naming m4 and m7. m6 is no longer an end, and m8 is
  gone: drop what you knew under the old version.
- `08-claim-on-rewritten-page`: a claim on that fresh page, `matched`. It
  names m4 and m7, and nothing of the history before the rewrite.
- `09-page-runner-without-runs`: a runner that doesn't attribute messages to
  runs. The list is left out.

Every message is invented.
