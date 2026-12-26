# occipital-module

The `ck-occipital` binary runs under the CortexKit daemon. It serves three things:

- **The app reader**, on its management surface: the operations the phone and
  desktop apps use for a chat. See [App reader](#app-reader).
- **Tool display data** (`tool-display/v1`): what tool providers write for
  their calls, and the apps' reads of it. See [Tool display](#tool-display).
- **The rich-UI reply teaching**, as a tool provider: Prefrontal copies the teaching
  text and its `rich_ui` stamp from the `tool.catalog` answer's `system_text`
  into plans for runners that stamp replies. The default build's catalog lists
  no tools.

Build the first-placement binary with:

```sh
cargo build --release -p occipital-module --bin ck-occipital
```

The optional `show-ui` feature enables the native `show_ui` tool and its
admission checks, alongside the same reply teaching:

```sh
cargo build --release -p occipital-module --bin ck-occipital --features show-ui
```

The phone cannot display `show_ui` records yet; enable the feature only once the
phone client supports those records. Neither build declares `rich-ui-carrier/v1`
or opens carrier routes; carrier support is not implemented yet.

## Running it

```text
ck-occipital --manifest      print the subc manifest, with the build's git commit, and exit 0
ck-occipital --version       print the crate version and full build commit, and exit 0
ck-occipital --subc <file>    serve (how the daemon starts it)
ck-occipital doctor ...       check Chat Views' data for ck doctor (doctor/v1); see doctor --help
```

`--manifest` and `--version` are answered before anything else. Neither takes what
the daemon hands a start, opens the store or connects to the daemon, so the
placement script can probe a staged binary. Serving also needs `--subc <file>`: the app reader
opens its own connections to the daemon through that file. `--version` prints
`ck-occipital <crate-version> <full-git-commit>` on one line (or `unknown` for the
commit when no usable commit could be derived).
In the manifest, the commit appears as `provenance.build_git_sha` for a
build from a clean tree, and as `provenance.build_git_sha_absence_reason`
(`declined_dirty`, `no_git_dir` or `never_derived`) otherwise.

A served module writes the fleet log through `cortexkit-log`: one file a day
under its data folder's `logs/`, filtered by `CK_LOG`. Each app request ends
with one summary line: the method, session, outcome and step timings, never
message text. It's at WARN for a refusal or deadline, at INFO for a send, a
Stop, an upload's finish or abort, or a read slower than 2 s, and at DEBUG for
other reads.

Every other start first proves that the daemon made it. Either proof does:

- **The registration channel:** a connection the daemon left open for this
  process, named in `SUBC_REGISTRATION_FD` (on Windows a pipe, named in
  `SUBC_REGISTRATION_PIPE`), whose other end is the daemon. A daemon that
  protects its settings gives only this one.
- **The launch nonce,** read from the descriptor the daemon names in
  `SUBC_LAUNCH_NONCE_FD` (on Windows from the pipe named in
  `SUBC_LAUNCH_NONCE_PIPE`), never from the `SUBC_LAUNCH_NONCE` environment
  copy.

Without either, the binary writes one stderr line starting
`ck-occipital: launch nonce unavailable:` and exits 2.

## Daemon configuration

Occipital is installed as a reserved module: only the process the daemon spawned
may register the id `occipital`. The module id is unchanged by the binary rename.
Its entry in `<config home>/cortexkit/subc.jsonc`:

```jsonc
{
  "version": 1,
  "modules": {
    "occipital": {
      "program": "/path/to/ck-occipital",
      "reserved": true
    }
  }
}
```

Neither build declares a `rich-ui-carrier/v1` capability, so the entry needs no
`reserved_capabilities`.

## App reader

The apps reach these operations through Callosum, and the desktop app directly:

| Operation | Kind |
| --- | --- |
| `session.transcript_page`, `session.display_read`, `session.details`, `session.media` | read |
| `display.views`, `display.template`, `session.tool_records`, `session.tool_detail`, `session.view_read` | read |
| `session.notices`, `session.wake_records`, `session.request_context` | read |
| `session.chat_watch` | watch |
| `session.chat_read` | read |
| `session.transcript_watch`, `session.display_watch`, `session.tool_records_watch`, `session.notices_watch` | watch |
| `session.enqueue_user_message`, `session.stop`, `session.stop_all`, `session.promote_send`, `session.chat_take_back` | send |
| `upload.begin`, `upload.chunk`, `upload.status`, `upload.finish`, `upload.abort`, `upload.place` | upload |
| `commands.list`, `commands.preview` | read |
| `commands.run` | send |
| `chats.removal_preview`, `chats.removal_status` | read (desktop only) |
| `chats.forget` | write (Agent Coordination only) |

`session.transcript_page` and `session.transcript_watch` take `view: "simple"`
for the apps' Simple view: only the person's messages, the agent's `say`
messages and the asks it files, the person's answers to asks, and the
messages a voice call hands the agent, and the agent's plain words: every text
part with words of a reply whose method is `text`, or, with no method
recorded, of the reply that ends a turn with no `say` message in it, each
trimmed to what the view draws. A hand-off's row carries `handOff: true`
in either view. Simple pages and claims are their own stream, with a version
ending `:simple:5`. A page reads back a bounded number of messages (a chat's
first newest page only its newest 400) and says where it stopped, so it can
hold fewer rows than asked; the apps page back while the screen isn't full.
The sample sets `phone-reader-simple-v8` and
`phone-reader-simple-hand-off-v8` show every case.

A transcript page, claim answer or watch notice names in `liveIDs` the
`live_id` that each of its rows was shown live under (Pi), so an app puts the
stored row in place of the live one; `phone-reader-live-ids-v4` shows it.

`session.display_watch` and `session.display_read` take `acceptOrderedFrames:
true`, with `acceptToolFrames` and `acceptMessageFrames`, for the ordered feed:
each block of a reply the runner orders (`block_order`) is placed by a `block`
frame the moment it is announced, and its content carries its `order`; a
reply streamed under a `live_id` is renamed to its stored `mid` by a `rekey`
frame; ordered notices and reads carry `ring`,
which a cursored `session.display_read` sends back as `sinceRing`, and `mode`:
`ordered`, or `plain` on a chat whose runner doesn't order its blocks (a host
that can't, such as Antigravity), whose notices carry the tool and message
frames instead; a mode change comes on a new ring. In an ordered chat, a reply
the runner didn't order shows only once stored. `phone-reader-ordered-v9` shows every
case. Stored reply parts carry
the same `order`. Without the opt-in the frames are as before.

While a tool call runs, `session.tool_records` serves its provider's start
record as `start` until its record arrives, and `session.tool_detail` serves
what the call has produced so far as `live`, with its `seq`, until its detail
arrives; asked with `after`, a `seq` the app shows already, it answers
`unchanged` while there is nothing newer. `session.tool_records_watch` with `acceptLive: true` adds a notice
`{callKey, liveSeq}` when that output grows. `phone-reader-tool-live-v2` shows
every case.

`session.view_read {session, harness?, messageId, callKey, read}` answers one of
a call's declared reads, the text its page shows now, such as a background
command's latest output. Chat Views reads the named message from the chat's
runner, takes the read's ids from the call where its view says, asks the
provider whose view declares the read, and passes its answer on unchanged.
Nothing is kept. A read the view doesn't declare is refused
`read_not_declared`, one whose ids the call doesn't hold `read_ids_absent`,
and one the provider refuses `read_refused` with its code; `read_unavailable`
is retried later. `phone-reader-view-read-v2` shows every case.

With `acceptRunning: true` on either operation or on `session.details`, a reply
carries `running`: the newest tool call still running (`{callKey, tool, pin,
startedAtMs}`), from the chat's live view, so it is there only while an app
watches the chat. A call of the agent's message tool is never it. An
`unchanged` answer to a newest page read carries it too, and a watch claiming
an empty page with `acceptRunning` sends its `unchanged` answer whenever the
session facts in it change, `running` among them; without the opt-in it sends
only claim verdicts. `phone-reader-running-v1` and
`phone-reader-running-v4` (two calls at once, one without a pin, and the
Simple view) show every case.

With `acceptTurnEnds: true` on either operation, a reply carries `turnEnds`:
the ids of the messages it covers that ended their run, as the runner
attributes them. A page covers its rows. A claim answer also covers every
message it compared, so an answer with no new rows still names a held message
whose run just ended. The list sits beside the rows and is left out when the
runner doesn't attribute messages to runs. `phone-reader-turn-ends-v1` shows
every case.

With `acceptTurnSaid: true` on either operation, a reply carries `turnSaid`:
for each row it covers, as for `turnEnds`, that ends a turn whose reply method
is unknown, whether that turn sent a `say` message (`{"<messageId>": true}`).
A turn is a run, or in history with no run ids, from a person's message, or a
module's when no turn goes on, to the last reply before the next one. Occipital reads a turn back from the runner,
up to 2,000 messages, when it starts before the rows it covers, and names it
only once it has read it whole: a row not in the map is undecided, never
`false`. A row the map names always ends a turn, so an app marks it
`turnFinal` for `chat::items` even where `turnEnds` is absent, as in imported
history with no run ids. The map sits beside the rows and is left out when it
names none.
`phone-reader-reply-method-v5` shows every case.

With `acceptHeldCopy: true` on either operation, a newest page and every claim
answer carry `heldCopy`, naming the copy of the chat they served. A claim that
sends it back is checked against exactly that copy while it is kept, so one
app's claim is never answered from another app's copy of the same chat. A page
back carries none. `phone-reader-held-copy-v5` shows every case.

An uploaded file goes into the model's prompt or into the session's project. An
app that asks for the prompt (`prompt: true` on `upload.begin`) gets it unless
what Occipital already holds about the session says its runner takes no uploads
or its model refuses the file's type; `upload.begin` never waits on the runner,
and with nothing held the file stays headed for the prompt. The send that names
the file checks again and copies it to the runner; a runner that can't answer
then holds the send. Otherwise the file is placed in the project, and the app
puts its path in the message text. `upload.place` is the app's fallback when a
send naming a prompt file is refused at once; one refused after a hold is listed
unsent with the refusal's code. A placement reads the chat's project folder
again and refuses for good (`destination_unsafe`, `detail.cause:
"project_folder_changed"`) when the project left the folder recorded at begin,
or `not_permitted` when the computer won't let Chat Views write there; either way
nothing is written and the upload stays whole until it expires (the begin's
`expires_at`, or a prompt finish's). `upload.begin` itself refuses a file for a
folder that isn't there any more (`project_folder_missing`, with its `path`). `upload.begin` answers
`placement_checks_folder: true`. A message naming files with no text, to a runner
that stores no message of files alone (the begin reply's `media_only: false`, or
unknown when the reply leaves it out), is refused `files_need_text`, so an app
can tell it from a request built wrong (`invalid_request`).

How many files one message may carry follows the session's model.
`session.details` reports it as `attachments` when the request carries
`attachmentLimits: true`: `maxImages` (files whose mime
starts with `image/`), from the model catalog's `limit.images_per_request`,
else 4; `maxFiles` (all other files), always 4; and, when known, `imageBytes`
and `imageLongEdgePx`, each the stricter of the catalog's and the runner's own
bound; the catalog's edge is the smallest of `limit.image_long_edge_px` and its
`above_images.<n>` conditions, since a request counts the chat's whole history;
and, when the catalog states it, `filesBytes`, the most bytes the other files
may take together (`limit.document_bytes_per_request`, held per message). A
send naming more images or more other files is refused `too_many_files`, and
one whose other files take more bytes is refused `files_too_large`, both before
anything is copied, with the limit in its `detail`.

With `messageTool: true`, `session.details` names the tool the chat's agent
talks to the person through, `messageTool: "say"`, when the session's plan
gives it prefrontal's `say`, and leaves the member out otherwise. The apps
offer their Simple view only where it's present. Occipital reads it from the
session's plan view and keeps each chat's answer for a minute.

Each reply row carries `replyMethod`, how the reply was meant to reach the
person as its runner recorded it when it was written (runner contract §9.28):
`"say"` (its plain text is work notes) or `"text"` (its plain text is the
agent's words to the person), absent when unknown, as for every reply written before runners
recorded it. Live reply words, `say` text and baselines carry the method of
the step that writes them, as they carry `richUi`. The apps read each row by
its own method, never by today's plan.

An answered `say` call is drawn as the agent's message when its row's method
is `say`, or when prefrontal's message record for the call exists: a
`message` part in the call's place, with the call's whole `text`. Any other
call named `say` is a tool card. Prefrontal
writes each call's message record before answering it (`display.write` with
`kind: "message"`, refused `display_writer_unverified` from any other writer),
and the part takes from it the message it answers (`replyTo`, with the quote
prefrontal verified), its media and how it alerted. A `say` still running is
already a `message` part, marked `pending: true` and holding only its text,
since a runner may store the step before its calls run. Prefrontal's record
isn't there yet then, so in a reply that records no `say` method the plan in
force tells whose call it is. One that failed stays
a tool card. The sample set `phone-reader-say-v6` shows each case, and
`phone-reader-say-pending-v1` one Model Runner turn on both watches.

A runner declaring `call_outcomes` (runner contract §4.7.2) records how each
call ended before it says so live, so a call's part shows its end, and a `say`
is sent or a failed card, while a slower call of the same step still runs and
none of the step's results are stored. The call's output joins with its stored
result; until then an exact read of the call has no `content` and the row says
so in `fullContentUnavailable`. `phone-reader-call-outcomes-v1` is the same
turn from such a runner.

Such an agent has already said everything through `say` when its turn ends,
yet it must end the turn with some text, and its plan tells it which one word
to use. Where the plan in force names that word (`turn_end_word`), Occipital
leaves each reply's closing line out of what it serves: the last line of the
reply's last drawn part, past its reasoning and with no call after it, when
that line is the word in any letter case, optionally after a message number
(`§41§`) and followed by one period. The part keeps what came before the line,
empty when nothing did, and is marked `closingRemoved: true`; the row's `text`
is cut the same way. Live, a trailing line that could still become one is held
back from every display feed until the next words, a call or a later block
rule it out. A line holding the word among other words, a `say` message, and
every reply while the plan names no word are left as they are.
`phone-reader-closing-word-v4` shows each case; it replaces
`phone-reader-turn-end-v1`, whose `endsTurn` mark is no longer sent.

An image a chat references is read with `session.media`: a thumbnail Occipital
makes from the runner's bytes (at most 1024 pixels on its longest side, upright),
or the original in pieces. Image file parts on a page carry the image's digest and,
once Occipital has read its first bytes, its drawn width and height. A video's
thumbnail read answers `video: {durationMs, width, height, codec}` from its
header, with a still of its first key frame beside it when one can be made (H.264
and HEVC on macOS, H.264 elsewhere). A video's file part on a page carries the
same facts as `video` once Occipital has read the start of its header, so an app
sizes the tile before the still arrives; `phone-reader-media-video-v3` shows each
case. A video an agent sends with `say` carries the same `video` on its `media`
item, and its still comes from `session.media` naming the `artifact` and the
`messageId` that sends it (`phone-reader-say-video-v1`). So does the thumbnail of a
picture sent with `say` (`phone-reader-say-picture-v1`); the original is read from
prefrontal by its artifact id.

`session.chat_take_back {session, harness?, ids}` takes back messages the person
sent, named by their `clientMessageId`s: one that waits is withdrawn at its
runner, one that ended undelivered is taken off the list. It answers
`{gone, stays}`. `gone` never run, and asking again answers the same. `stays`
names why each other one stays: `delivered` (too late), `unavailable` (it goes
on waiting; try again), `unsupported`, or `unknown` (the runner's answer got
lost; the chat list says how it went once Chat Views found out). A send that
comes after it was taken back is refused `taken_back`. The chat entry's `sender`
carries `takeBack: true` when a waiting message can be taken back, and
`stopAll`, which says whether "Stop everything" (`session.stop_all`) can be
offered: the session's runner serves it and the grant includes `interrupt`. The
member is missing while the runner's description can't be read.
`phone-chat-take-back-v2` and `chat-list-stop-all-v1` show every answer.

`session.enqueue_user_message` takes `ageMs` beside the message: how many
milliseconds ago the person wrote it, for one that waited in the app before it
went out. A message wakes its agent if the person had put it to sleep before they
wrote; one written before that Sleep waits until the agent wakes
(`awaits.reason` `agent_asleep`). Occipital tells prefrontal of every accepted
message (`agent.person_wrote`), so an app needn't wake the agent itself where
Occipital provides `wakes-sleeping/v1` and prefrontal `person-wrote/v1`. A repeat
under the same `clientMessageId` may name another age.

`session.promote_send` is "Send now": a message the person sent, still waiting
for the running turn to end, joins that turn instead. The app names it by its
`clientMessageId`, and Occipital asks the runner's `session.promote` about the
send its receipt recorded. The runner decides in one step with its queue and
answers `promoted`, `delivered` (the turn ended first, nothing runs twice),
`not_promoted` with a reason, or `not_queued`, passed on unchanged. A press
retried under the same `clientRequestId` gets the first answer again. A runner
that doesn't declare `send_promote` is refused `unsupported` without a call. A
chat's `sender` carries `promote: true` when the app may offer it: the runner
declares `send_promote` for the session, and the grant includes `steer`.

`session.request_context` answers the system text and the tools of the plan in
force on a session, from its runner's `session.plan_view`, with the members
spelled the apps' way (`appliedAtMs`, `newestStep`, `inputSchema`) and the text,
tool schemas and UTF-8 byte offsets unchanged. It is the request as the plan
built it, not a copy of one sent to a provider, and it holds none of Magic
Context's head messages, which Magic Context serves itself. A runner that
doesn't declare `plan_view` is refused `unsupported` without a call; `no_plan`
and `too_large` keep their codes.

Admission reads only what the daemon attests on the route: a Callosum route
(`reserved:callosum`, with the device label `fed-<class>:<fingerprint>` it
stamps) for the phone (`phone`), its simulator (`sim`) or a paired app
(`app`, such as the desktop on another computer), never a paired computer or
another class; or the desktop on this computer, by the daemon's operator-app
stamp. The stamped desktop may do what the phone may: read, send, Stop, Stop
everything, Send now, upload and run commands, each command still checked by
its module. A plain local caller without the stamp gets nothing: it is refused
`operator_carrier_required`, as prefrontal refuses it, most likely a desktop
build not yet trusted with `ck app trust`. Everything else is refused
`carrier_op_not_permitted` before the request is read further.

A session is found through Entorhinal by its runner and session id. Broca
sessions are read from Broca; OpenCode 2, Claude Code, Pi and Antigravity
sessions from Thalamus's runner (`thalamus-harness`, harnesses `opencode2`,
`claude-code`, `pi` and `antigravity`), and Pi sessions also from Thalamus's Pi runner (`thalamus-pi`)
until they move; all through the llm-runner contract. A harness recorded on a
runner that doesn't host it is refused. Broca's stored messages are decoded
directly; the others go through the contract's display projections first, so
every harness reaches the apps in one row shape. The module calls
them, and Entorhinal, as `reserved:occipital`, proved by its registration; the
runners check that principal against the session's plan before taking a send
or a Stop. Any other runner's session is refused `session_unknown`, naming that
runner. A session whose plan doesn't let Occipital read it (the runner refuses
`scope_owner_mismatch`) is refused `chat_not_readable` on every read and watch,
with no detail, so the app stops reading it and says it can't be shown
(`phone-reader-chat-not-readable-v1`). A chat whose data are missing on this
computer says whether it comes back from the backup, and what it waits for
(`chat-list-restoring-v1`).

Watches wait in their own pool of handler slots, so open chats never hold up
reads and sends. Each watch ends with a stream end when the app cancels it,
when its route goes, or when the daemon drains the module.

## Tool display

Tool providers write each call's record, completion and detail with
`display.write` on Occipital's tool-provider route, keyed by the writer the
daemon attests. Occipital fetches each provider's view of a tool version
(`tool.views`) off the write path, and again when the provider's version
changes. The apps read views, templates, records and details beside the
transcript pages, which carry each call's `callKey` and `schemaPin`. A write
joins a call only through a view its own writer serves for the pin the runner
stored for the call; Occipital keeps that pin while it builds pages. A
template that fails Occipital's checks is left out, and its calls draw as the
plain chip. The apps' wire is pinned by the sample set
`occipital-app-reader/test-vectors/phone-reader-tool-display-v1/`.

Records, completions, views and call pins live in `display.db` beside the
store, and details in `display-details.db`. Engram backs up `display.db`,
since a provider writes each record once; details are left out, since they
are large and can hold file contents. Records are kept 180 days and details 14
days, with 4 GiB as a safety limit on all details together.

## Commands

A command is something a module lets the person do from the apps directly,
without asking a model, such as Magic Context's flush. A module that has
commands provides `user-commands/v1` and serves `commands.describe`,
`commands.preview` and `commands.run` on its management surface, admitting
them only from `reserved:occipital`. The wire shapes are the
`cortexkit-role-user-commands` crate's.

A session subject is `{runner, harness, session}` as the session's runner and
the modules serving it key it. The apps take it verbatim from `session.details`
when the request carries `commandSubject: true`, as `subject`, rather than
building it from the runner name Entorhinal records, which for a Pi chat is
`thalamus-pi` while its host is `thalamus-harness`.

The apps ask Occipital. `commands.list {subject}` lists the commands of every
ready module whose manifest provides the capability, for the subject's kind
(session, agent, computer, project or workspace), each named by its module.
Occipital keeps each module's description per build, read again when the
module is placed on another. A description whose digest doesn't match its
commands is left out whole. Within one that matches, each command is read on
its own: one this build can't decode (a kind added to the contract later), one
that fails its checks, and two that share an id are left out alone, and the
module's other commands stay listed. A preview or
a run names its module and command, and Occipital checks it against that
command's declaration before relaying it, then passes the module's answer on as
it came.

The module can't see which app asked, so Occipital checks the app's route and
forwards what it verified as `caller`: `{app: "desktop", admission:
"operator_app"}` for the stamped desktop, and for a paired device its class
and fingerprint: `{app: "phone", admission: "phone", device}`, the same with
`app: "sim"` for the phone simulator, and `{app: "app", admission:
"paired_app", device}` for a desktop on another computer. A route with no such facts is refused
`carrier_op_not_permitted`. A run is never sent twice: one sent but unanswered
is refused `command_outcome_unknown`, and the app asks again under the same
`request_id`, which the module answers from its stored reply. Refusals keep the
contract's codes (`invalid_params`, `unknown_command`, `unknown_subject`,
`caller_not_admitted`, and `unavailable`, where the module couldn't take the
call and nothing ran, so the app may repeat it under the same `request_id`); an
unreachable module is `command_unavailable`, an
answer in a shape the apps can't read `command_reply_invalid`, and any other
refusal `command_refused` with the module's code in `detail.moduleCode`.

## Notices

A notice is a module's message to the agent, such as Magic Context's
reminders or prefrontal's status line. A runner delivers one either as its own
message, which is a transcript entry like any other, or riding the next tool
result, which makes no entry. Occipital keeps each riding notice it learns of,
from a page read's `notices` fact or the runner's `notice_delivered` event, in
`notices.db` beside the store. The apps read a call's notices with
`session.notices` and learn of new ones from `session.notices_watch`, beside
the pages, as `{sender, text, deliveredAs}` in delivery order. `deliveredAs`
is the runner's own name for the form, such as `tool_result` for a ride or a
turn-scoped system note; a page read's form replaces one a live event left at
its default. They are not
tool records: no tool provider writes them. Engram backs up `notices.db`,
since a runner may prune its own record of a notice. Notices are kept 180
days. A module that fronts voice calls is the exception: its notice records
hold what was said on a call, and stay for as long as the file does. The apps' wire is pinned by the sample set
`occipital-app-reader/test-vectors/phone-reader-notices-v1/`.

A wake record says what a wake held, so the apps draw it as chips. The waking
module writes it before the send, with `display.write` and `kind: "wake"` on
the tool-provider route, keyed by its own send id; the sender is the writer the
daemon attests. Occipital declares `wake-record-display/v1` and keeps each
record in `notices.db`, once and unchanged, for 180 days. A page read records
which send each message came from, from the runner's `sender` and `send_id`
read facts. The apps read records by message id with `session.wake_records`,
and a riding notice carries its send's record as `wake` in `session.notices`.
The wire is pinned by `phone-reader-wake-records-v1`.

A notice record is the data a module writes for one of its own notices, such
as a background command that finished, so the apps draw the notice as a card
from the module's own notice view. The module writes it before the send, with
`display.write` and `kind: "notice"`, or announces it on the bus for
`display.read`, keyed by its own send id. Occipital declares
`notice-record-display/v1` and keeps each record in `notices.db` as it keeps a
wake record. A record joins its row, or its riding notice, through the send
the runner named, and only when its writer serves the view the record names:
the notice view key `nv1:<writer>:<name>:<version>`, which Occipital keeps
beside the tool views and serves only from the writer the key names. The apps
ask for records with `acceptNoticeRecords: true`: `session.wake_records` then
adds `notices` by message id, and `session.notices` adds `noticeRecord` to
each notice. Without it both replies are unchanged. The apps fold notices that
share a sender and `key`; Occipital doesn't. The wire is pinned by
`phone-reader-notice-records-v1`.

A wake record may point at another module's notice record as
`notice_record: {writer, id}`, such as prefrontal's wake for a background
command AFT ran, whose record AFT keyed by an id it never sends. The wake's
row, or its riding notice, then gets that record under `notices` or
`noticeRecord`, in place of the wake's own card, only when the wake holds that
one notice and nothing else (one item, no `omittedItems`), the record is kept
for the wake's session under that writer, the writer serves its view, and its
`data` fits the view's data schema. Otherwise the reply carries the wake record
alone. The wire is pinned by `phone-reader-wake-notice-record-v2`.

## Agent moves

When Entorhinal moves an agent to another computer, Occipital carries its
chats' display data with it: call pins, tool records, completions and details,
riding notices, wake and notice records, the map from message to send, and queued and
unsent sends, for the sessions the move carries. It serves the agent-data
contract (`cortexkit-role-agent-data`) on the `agent-data` internal service, to
`reserved:entorhinal` only (anyone else is refused `caller_forbidden`), with
the one ref kind `agent`. The rows travel as one stream through Engram's
session door; an agent with no rows here carries none.

A computer that doesn't run Occipital takes the agent anyway: its rows wait
there, and once Occipital is installed, Entorhinal imports them late. An agent
that moves on first carries them to its next computer. Until the late import,
the apps show that computer's chats without their tool cards and notices.

From the source's `prepare` until the move ends, a send to a moved session is
refused `session_moving`; after the source's `release`, it is refused
`session_held_elsewhere`, with the new computer as `detail.holder`. When the
release saved the agent to an archive file, the same code names the archive as
`detail.archive` instead, until the agent is brought back here. The app
keeps the draft. A send answered before the move keeps its receipt. Each
move's step is a file in `moves/` in the store's folder, synced before an op
replies.

Once the runner here has let a moved session go, it refuses reads of it too,
and a page, details or other read reaches the app as the same
`session_held_elsewhere`, with `detail.holder` when the runner names the new
computer, so the app reads the chat where the agent lives rather than
retrying here (`phone-reader-read-moved-v1`).

A runner holding the session of an archived agent refuses its reads and sends
with the same code, naming the archive as `detail.archive` and no computer.
Occipital passes it on as "this chat's agent is archived", and the app says
so instead of looking the agent up (`phone-reader-archived-v1`).

## Project removal

When the person removes a project, the desktop shows two choices for the chats
selected for deletion on each computer, both unchecked: `display` (the chats'
tool cards, their output and their notices) and `send_records` (Chat Views'
receipts and waiting-list lines for the messages sent to them).

`chats.removal_preview {projectId, chats: [{runner, harness, sessionId}]}`
(1 to 1,000 chats) counts both groups as they stand now and answers
`{reviewDigest, computer, projectId, groups}`. `computer` is this computer's
id from Agents and Projects (`node.self`); until it is known the preview is
refused `computer_unknown`. The desktop puts `reviewDigest` in Agents and
Projects' removal receipt with the groups the person selected. A review no
receipt names within 7 days is dropped.

Chat Views then works alone, so the removal finishes even if the desktop
closes. It reads its own receipt entries (`project.removal_receipts`) while a
review is open, and asks Agent Coordination which reviewed chats it deleted
(`project.removal_deleted_chats`). Only those chats lose anything, and only
the rows kept when the preview was taken: a chat that was kept keeps
everything, and a row written later stays. A message still being resent is
never touched, since removing it would stop the resend, and a waiting-list
line whose state moved after the review stays with its message.

`chats.removal_status {removalId}` reads how it went: `state` is
`no_receipt`, `waiting`, `done` or `review_expired`, and each group reports
`selected`, its `state` (`waiting`, `done` or `none_removed`) and `deleted`,
`alreadyGone`, `changed` and `kept`. It reads only. Callosum offers both
operations to a paired desktop, never to the phone.

`chats.forget {chats: [{runner, harness, session}]}` (1 to 50 chats) is for Agent
Coordination alone, which calls it before it deletes a chat such as a quick
session. It deletes everything kept here for those chats and answers `{forgotten:
[{runner, harness, session, outcome}]}`, `outcome` being `deleted` or
`already_gone`. While the chats are still being read it is refused
`provider_unavailable`, and the caller asks again.

## Store

The daemon names the store in HELLO_ACK's storage descriptor, normally
`<data_home>/cortexkit/occipital/store.db`. Occipital opens it with
cortexkit-store, which holds the single-writer lease and protects the folder
and file for the current user; every write goes through the store's fenced
write. The schema version is SQLite's `user_version`, and migrations only
move forward. If HELLO_ACK names no store, or the store cannot be opened, the
binary writes one stderr line starting `ck-occipital: store unavailable:` and
exits 1. A store written by a newer build is left untouched: the binary writes
one stderr line starting `ck-occipital: store version unsupported:` and exits 1.

Schema version 1 holds one table, `native_records`, the records of native
`show_ui` calls. Rows are never deleted.

The app reader keeps its own tables beside it, each with its own cortexkit-store
migration chain: the receipts that answer a repeated send (kept 48 hours), the
sends a runner holds or did not deliver, the uploads in progress, and project
removals' reviews (kept 7 days) and outcomes (kept 30 days). Upload
contents wait in `upload-blobs/` in the store's folder until they are placed in
the session's project folder. Until HELLO_ACK has named the store, app requests are
refused `provider_unavailable`, which the apps retry.

At every start the module writes `engram-catalog.json` beside the store, so
Engram's nightly capture backs the store and `display.db` up whole while the
module runs and leaves `upload-blobs/` and `display-details.db` out. Serving an older restored copy is safe: the module
never sends a message again on its own, a repeated send from an app reaches
the runner under the same key and is answered with the existing send, and an upload
whose partial file is missing resumes from the bytes still there.

## Reply teaching (system text)

In both builds, a `tool.catalog` request with a `system_text` item that has neither
a preset nor params gets the reply teaching text: the display tags a reply may
use, generated by `occipital-lang` from the catalog's `teaching.reply` section.
The answer carries
`rich_ui: {dialect, catalog_digest}` from the language's version descriptor, so a
runner stamps the replies of every run that froze it and the phone draws them
with tags. The manifest declares `system-text-default/v1` because Occipital
serves no system-text presets; a preset or params on the item is refused as
`invalid_request` naming `system_text.preset` or `system_text.params`.
The teaching text and its dialect/catalog stamp are byte-for-byte identical
between builds. The answer's `tool_names` is empty by default and `["show_ui"]`
with the feature; the teaching is not rewritten to enable interactive calls.

## Native call admission (`show-ui` builds only)

Discovery (`role.describe` and `tool.catalog`) works without a scope stamp.
`show_ui` is admitted in the following order; within a step the first member in
name order is reported:

| Order | Code | Refusal |
| --- | --- | --- |
| 1 | `kind_unsupported` | `kind` is `html` |
| 2 | `route_unscoped` | No daemon-stamped route scope |
| 3 | `unknown_argument` | An argument outside the closed input schema |
| 4 | `argument_missing` | A required argument is absent |
| 5 | `argument_invalid` | An argument has an invalid type/value, canonical `data_columns` exceeds 1 MiB, or the reference descriptor is malformed/over 4,096 compact JSON bytes |
| 6 | `argument_forbidden` | `data_columns` without `data_format`, or `data_format` without `data` |
| 7 | `references_unavailable` | A descriptor names a nonempty set whose metadata requires the carrier |
| 8 | `data_reference_unknown` | `data` names a reference, but no records are available |

`output_refs` is an open descriptor object with required `set_id`, `mid`,
`dialect` (nonempty strings), `count` (unsigned integer), `digest` (64 lowercase
hex), and optional nonempty `call_key`. Unknown descriptor members are ignored.
The call does **not** contain the records array. Its records can only be paged
through `session.output_refs` by an admitted carrier, so nonempty sets are refused
until carrier support exists. Empty sets (and calls with no descriptor) prepare
an empty reference map, no data snapshot and no fetched bytes. Validation of
each reference's resolved, unresolved, too-large or held state
belongs to that later metadata-read path, not to call receipt.

The prepared call retains only the scope's owner, ref and epoch and the route's
principal as provenance. Bind identity fields are neither retained nor used for
admission. Native execution checks with `occipital-lang` inside an unwind
boundary. Only `CheckResult::ok()` can produce `stored`, and only after a fenced
write commits. Other check results produce `check_failed`; host errors, panics,
oversized results and failed writes produce `failed` with a stable code.

The complete tool-result/v1 envelope is capped at 32,768 UTF-8 bytes before
writing. Diagnostics in its serialized check are trimmed warnings before errors,
last first, preserving the outcome and increasing the omitted count. The original
check result is never modified. If no diagnostics remain and the envelope still
does not fit, the call returns `result_too_large` without storing anything.

Native records leave `data`, `data_format`, `data_columns` and `output_refs` NULL.
Reference metadata and data persistence require carrier-authorized paging, which
is not implemented here.
`cargo run --locked -p occipital-module --features show-ui --example show_ui_samples` regenerates
the samples in `test-vectors/show-ui-v1/`; tests compare their literal outcomes
and codes, and regenerate the deterministic envelopes for comparison. Record ids
in samples are normalized to a fixed valid id; production uses 128 OS-random bits.
The 32,769-byte `oversize_candidate` is labeled as a candidate, never a reply:
its matching call returns the small `failed`/`result_too_large` envelope instead.
