# phone-reader-quick-session-v1

A quick session as the apps get it through Chat Views: a chat no agent owns,
opened with prefrontal's `session.open`. Entorhinal has no record of it, so
Chat Views opens it straight on its runner, Model Runner for `harness: "broca"`
and Third-Party Harnesses for the others. The session's plan names Chat Views a
reader, and a sender with idle start and `interrupt`, so the apps read it,
send, and stop it as in any chat. The app names the session as it always does
(`session`, `harness`), with no new parameter.

Each file is the frame Chat Views' own handlers serve, with its request beside
it (`….request.json`). The runners' recorded replies stand in for the runner:
Model Runner's `broca-quick-session-direct-v1` (prefix `model-runner`) and
Third-Party Harnesses' `thalamus-quick-session-direct-v1.1` on OpenCode 2.5.1
(prefix `opencode2`).

- `01-page`: the newest page, including a message with a picture.
- `02-details`: `session.details` with `commandSubject: true`. `sender` is the
  plan's grant: show the composer, and Stop since `sender.interrupt` is true.
  The modes differ by runner (`turn_system` on Model Runner,
  `turn_system_cleared` on OpenCode 2), and OpenCode 2's carries
  `promote: true` (Send now). There is no `subject`, so the app lists no
  commands for the chat.
- `03-send`: a message the person sends, accepted.
- `04-stop`: Stop on a running turn, answered `stopped`.
- `05-send-not-granted`: a send on a chat whose plan doesn't name Chat Views a
  sender: `enqueue_not_authorized`. The app keeps the words.
- `06-page-released` (OpenCode 2): after the owner released the chat, it still
  reads until the runner erases it. A send then is refused
  `session_released`, which the app treats as final.
- `07-page-never-held`: a name the runner never held. Model Runner says so,
  and Chat Views answers `session_unknown`. OpenCode 2 answers an empty chat
  that grants nothing, which Chat Views serves as one: no messages and no
  `sender`. The apps never read such a name, since prefrontal answers
  `session.open`, and lists the session, only after the runner accepted its
  first send.
- `08-page-deleted` (Model Runner): a chat the runner deleted:
  `session_unknown`.
- `09-page-ambiguous` (Model Runner): a name the runner finds under more than
  one project, so it can't tell which chat is meant: `session_unknown`. A
  send to it is refused `not_found`, as a send to any unknown session is,
  never held for a resend.

A quick session has no project folder, so its files go only into the prompt:
`upload.begin` refuses a file for the folder, one the model can't take, or one
too large to send with `media_unsupported`, as `phone-reader-unrecorded-v3`
says. A file the prompt takes is sent as in any chat
(`phone-uploads-prompt-v3`).
