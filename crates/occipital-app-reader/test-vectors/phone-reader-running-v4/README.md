# phone-reader-running-v4

This set replaces `phone-reader-running-v3`, which stays frozen with the versions before it. Simple pages now name Simple rule 5 (`:simple:5`). The Simple view now shows every text part with words of a reply whose method is `text`, wherever it sits in its turn, and, with no method recorded, every text part with words of the reply that ends a turn with no `say` message in it. Rule 4 showed only the last text of a turn's last reply. This set's rows read the same under the new rule, so only the Simple versions, and the `heldCopy` names that digest them, change.

What v3 said, still true:

The session's `running` fact, as in `phone-reader-running-v1`, in the cases
that set doesn't show: two calls running at once, a call without a pin, the
Simple view, and `unchanged` answers. An app that sends `acceptRunning: true`
on `session.transcript_page`, `session.transcript_watch` or `session.details`
gets it beside `lastRun`:

```json
"running": {"callKey": "…", "tool": "bash", "pin": "tp2:bash:…:2", "startedAtMs": 1796901958469}
```

- **The newest call wins.** While two calls run, `running` names the one that
  started last. When it ends, the other is named again.
- **`pin` is there only when the runner named one.** A call without a pin
  still has a key and a tool, so the app can look up its record. Without a
  pin there is no view, so no summary: the library's `call_words` gives
  "Using <tool>". A call without a key is never named, since the app couldn't
  look it up.
- **The Simple view carries it.** `running` is a session fact beside the rows,
  so it is there in the Simple view too. The Simple view shows no tool rows.
- **`unchanged` answers carry the session facts.** Read `unchanged: true` as
  "the rows you hold still stand", then apply the session facts it carries.
  For an app that sent `acceptRunning`, an `unchanged` answer without
  `running` means no running call is known.
  - A watch whose claim holds an empty page (`claim: {heldVersion}` alone,
    common in the Simple view) is answered `unchanged` while the page stays
    empty. The watch sends that answer whenever the session facts in it
    change: `running`, `lastRun`, `model` and the rest. Its claim stays as it
    was.
  - A newest page read whose `activityToken` still matches is answered
    `unchanged` with `running`. The token is the runner's and moves with the
    runner's own events, not with Chat Views' `running`.

Chat Views learns that a call runs only from the chat's live view, so the
fact is there only while an app watches the chat (a display watch or read
within the last minute). Without one, `running` is absent, which means
unknown, not idle.

## Files

Model Runner's recorded `bash` turn (`broca-running-pinned-call-v1`), whose
call a stand-in shell provider holds. Two frames are made up for this set: a
`read` call starting while `bash` runs and ending before it, with a key and
no schema pin, as a runner that pins no tools sends it. Every other frame is
the recording's. The app first opens the chat's live view with a display
read.

- `01-simple-page-before-the-turn`: the Simple view's newest page before
  the turn. It holds no rows: the Simple view shows neither of the turn's
  first two rows. The app then watches it with `claim: {heldVersion}` alone.
  The watch says nothing while nothing changes.
- `02-simple-watch-bash-running`: the `bash` call runs. The page is still
  empty, so the watch's notice is its `unchanged` answer, carrying `running`
  with a `pin`.
- `03-simple-watch-newer-call-without-pin`: the `read` starts while `bash`
  runs. `running` names the `read`, with no `pin`.
- `04-simple-page-two-running`: the Simple page while both run names the
  `read`.
- `05-page-unchanged-token-running`: a newest full page read naming the
  activity token it was just given. The answer is `unchanged`, with `running`.
- `06-simple-watch-older-call-again`: the `read` ends. `running` names the
  `bash` call again.
- `07-simple-watch-run-ended`: the `bash` call ends and the run finishes. The
  turn records no reply method and sent no `say` message, so its final reply
  is its answer, and joins the Simple view. The page is no longer empty, so
  the watch answers its claim of the empty page `cursor_expired`, with the
  page holding that reply in `resync`. The notice has `lastRun` completed and
  no `running`.

The watch's request is the same in 02, 03, 06 and 07.
