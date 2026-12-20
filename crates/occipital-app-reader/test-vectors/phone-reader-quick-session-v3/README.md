# phone-reader-quick-session-v3

This set replaces `phone-reader-quick-session-v2`, which stays published unchanged. `upload.begin` replies now also carry `placement_checks_folder: true`: a placement reads the chat's project folder again and refuses (`destination_unsafe`, `detail.cause: "project_folder_changed"`) when the project left the folder recorded at begin. `phone-uploads-folder-check-v1` shows those cases. A prompt upload's `upload.finish` reply also carries `expires_at`, when it expires unless a send carries it first.

This set adds to `phone-reader-quick-session-v1`, which stays frozen: the
watches, a claim on reconnecting, the files a message may carry, an upload
and the send carrying it, a failed lookup and a recorded chat as the
control. One correction to v1's README: its `01-page` holds the two text
messages from before the picture, not the picture. Here the picture's rows
come in `03` and `04`.

A quick session is a chat no agent owns, opened with prefrontal's
`session.open`. Agents and Projects has no record of it, so Chat Views opens
it straight on its runner, whose plan names Chat Views a reader, and a sender
with idle start and `interrupt`. The app names the session as it always does
(`session`, `harness`), with no new parameter.

Each file is the frame Chat Views' own handlers serve, with its request beside
it (`….request.json`), on a paired phone's route. The runners' recorded
replies stand in for the runner: Model Runner's `broca-quick-session-direct-v1`
(prefix `model-runner`) and Third-Party Harnesses'
`thalamus-quick-session-direct-v1.1` on OpenCode 2.5.1 (prefix `opencode2`).

- `01-page`: the newest page, two text messages.
- `02-details`: `session.details` with `commandSubject` and
  `attachmentLimits`. `sender` is the plan's grant, `attachments` says how
  many files a message may carry, and there is no `subject`: the app lists no
  commands for the chat.
- `03-watch-transcript-00` and `-01`: a transcript watch holding `01`'s rows
  as its claim. It answers at once, `matched` with no new turns. Once the
  person's picture message and its reply are stored, its notice is `matched`
  with them as new turns, the picture as a `file` part.
- `04-claim`: the same claim read again, as an app does when it reconnects:
  `matched` with the same new turns.
- `05-watch-display-NN`: a display watch. `00` is what it sends on opening,
  and the later frames are the run's live words, from the runner's recorded
  live events.
- `06-upload-begin`, `07-upload-chunk`, `08-upload-finish`: a picture
  uploaded with `prompt: true`. Its destination is `prompt`: the chat has no
  project folder, so a file goes only into the prompt. A file for the folder,
  one the model can't take, or one too large to send is refused
  `media_unsupported`, and so is `upload.place`. The chunk's bytes travel
  beside its request and aren't in the file.
- `09-send-picture`: the send carrying the picture as a `file` part, accepted.
  Chat Views copies the file to the runner first.
- `10-page-lookup-failed`: Agents and Projects can't be reached. A read
  answers `provider_unavailable`, which the app retries. Chat Views never
  opens the chat on its runner then: only Agents and Projects' answer that it
  has no record does that.
- `11-details-recorded`: the control, the same chat when Agents and Projects
  records it, as an agent's chat. It is read through that record, and its
  details carry a `subject`.

Two answers are the test runner's own, since the recordings don't hold them:
each upload piece's `received` count, and, for Model Runner, the chat's newest
message after the picture, taken from its recorded read.
