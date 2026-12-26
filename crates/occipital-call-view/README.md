# cortexkit-occipital-call-view

What the page of an agent's tool call shows, described once for every CortexKit app.

An app hands over one call and what it knows of it, and gets back what to show: a head, at most one button, and parts in reading order, such as a card of output, numbered lines, search matches or a message. A part never says how it is drawn, so each app draws it in its own way.

The crate reads nothing, keeps nothing and starts nothing. A tool, a state or an answer that no builder knows ends at the call's plain fields, never at an error.

## In Rust

```rust
use occipital_call_view::{Call, RawValue, Shown, choose};

let input = RawValue {
    text: Some(r#"{"path":"src/station.rs"}"#.into()),
    ..RawValue::default()
};
let output = RawValue {
    text: Some("1: pub struct Station;\n".into()),
    ..RawValue::default()
};
let call = Call {
    status: Some("completed"),
    ..Call::new("read", &input, &output)
};
let Shown::Built { view } = choose(&call) else {
    panic!("a read has a page");
};
assert_eq!(view.head.unwrap().title, "station.rs");
```

Text is shared: `Text` is a range of the call's one text and reads as a `&str`, so an output of a few megabytes that a card, its Copy button and a list of lines all show is held once.

`Zone::Local`, the time zone of the computer the code runs on, needs the feature `local-zone`.

## As JSON

`choose_json` takes the same call as a JSON object and answers in JSON. Only `tool` is needed; a member that is missing, unknown or of another type says nothing.

| Member | Meaning |
| --- | --- |
| `tool` | The recorded name, with or without a harness's prefix. |
| `input`, `output` | `{text, bytes, shortened}`. |
| `status`, `isError`, `unanswered` | How the call ended, as the transcript has it. |
| `startedAtMs`, `finishedAtMs` | Unix milliseconds. |
| `media` | The files the call returned: `[{name, mime, bytes, sha256, width, height}]`, `bytes` being the size. |
| `record`, `completion`, `detail` | What the tool's module keeps of the call. |
| `runs` | Whether it still runs. |
| `counted` | Whether the app counts the running time beside its own title. |
| `author`, `authorId` | The name and the id of the Fonso whose call it is. |
| `readingWhole` | Whether the app is still reading the whole call. |
| `shell` | For a command, `"awaited"` while the app waits for the shell module's list, or `{row, text}`: `text` is what it printed, and `row` is `{taskId, state, background, stoppedByPerson, startedAtMs, endedAtMs, exitCode, ending}` with `state` `"running"`, `"ended"` or another word for one that hasn't started, and `ending` `"stopped"` or `"timedOut"` where there is no exit code. |
| `now`, `zone` | The present moment, and `{now, at}`: minutes east of UTC now and when the call started. |
| `names` | `{id: name}` of the Fonsos the app knows. |
| `page` | What the app knows of the page the tool's module wrote: `"none"`, `"reading"` or `"drawable"`. |
| `builderFirst` | Whether this crate's page goes before the module's for the tools in `BUILDER_FIRST`. |

The answer, where a member marked `?` is left out if it has no value, and `spans` and `marks` are lists of `[start, end]` in UTF-8 bytes of the `text` beside them:

```text
Shown          {show: "view", view: View} | {show: "page"} | {show: "reading"} | {show: "nothing"}
View           {head?: Head, action?: {label, opens: {kind: "work"|"ask"|"link", id}}, parts: [Part]}
Head           {icon, title, beside?, outcome?: Outcome}
Outcome        {label, tone: "muted"|"warning"|"danger"|"success", running}

caption        {kind, label, facts: [string], copies?}
output         {kind, text, fold?: {head, tail}, format: "literal"|"json"|"source", file?}
facts          {kind, facts: [{icon?, label?, text, copies?}]}
outcome        {kind, label, tone, running}
table          {kind, rows: [{name, text, code?}], refusal?: {title, detail?}}
state          {kind, state: "running"|"ended"|"accepted"|"failed"|"info", mark?: "check"|"package", words, beside?}
hint           {kind, text, style: "quiet"|"info"|"dashed"}
lines          {kind, path, first, lines: [string], more?}
linesAt        {kind, path, label, rows: [{number, text}], more?}
matches        {kind, files: [{path, lines: [{number, text, spans}]}]}
sourceMatches  {kind, sources: [{icon, name, agent?, detail?, lines: [{text, spans}]}]}
changes        {kind, changes: [{path, hunks: [{title, numbered, lines: [{change: "same"|"added"|"removed", old?, new?, text, marks?}], plain: [{before, text, marks?}]}]}]}
picture        {kind, name, detail?, mime?, sha256?, width?, height?}
words          {kind, text, characters?}
parties        {kind, from: {name, agent?}, to: [{name, agent?}], note?}
rows           {kind, rows: [{label, agent?, detail?, state?: {tone, text}}]}
```

- `file` is the name whose language colours the source.
- `characters` is there only when the card starts folded.
- `agent` is the id of a Fonso, by which an app shows its picture. It is there only when the call holds the id, and is never guessed from a name.
- An icon is one of `command`, `folder`, `server`, `timer`, `file`, `image`, `search`, `change`, `message`, `room`, `work`, `rows`, `archive` and `control`.
- Every picture among `media` shows on the page, whichever tool returned it. A page has at most eight, and a `hint` below them counts the others.
- A kind that a later version adds carries its words in `plain`, so an app that doesn't know the kind can still show them.

`tests/calls` has a call and its answer for every tool, against which the apps test their drawing.
