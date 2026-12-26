# Writing tool templates

A tool provider can give each of its tools a rich row in the apps'
chats, and a page the person opens by tapping the row. It does so with a
**view**: its answer to `tool.views` for the tool's pin, the
`tp1:<tool>:<schema digest>:<semantics>` string that names one version of
one tool's definition (the tool-provider contract, §2.1). A view holds the schema of the records the provider writes
for each call (`display.write`, the tool-display contract) and up to two
templates, small programs the apps run to draw the row and the page.

```json
{"record_schema": {"name": "aft.bash", "revision": 1, "fields": {"exitCode": "integer"}},
 "reads": [],
 "template": {"row": {...}, "page": {...}}}
```

Without templates (`"template": {}`), the call draws as the plain chip, and
its records are still kept. A template that fails the checks below is never
drawn either: that call falls back to the plain chip.

## The template document

Each template is an `occipital.template/1` document:

```json
{"schema": "occipital.template/1",
 "profile": "tool_row",
 "executionDialect": "1.0",
 "catalog": {"version": "1.1", "digest": "sha256:..."},
 "reads": [],
 "source": "..."}
```

- `profile` is `tool_row` for `template.row` and `tool_page` for `template.page`.
- `catalog` names the tool catalog. `occipital-check --catalog` prints the exact
  version and digest to put here.
- `reads` names the view's declared reads the template uses (below), or is
  empty.
- `source` is the program, at most 64 KiB of UTF-8.

To fix or improve a template later, serve the new one with a higher
`template_revision` in a new module version. The record schema and reads of a
pin never change.

## What a template sees

- **`input`:** the call's arguments, typed by the tool's own input schema. A row
  gets them shortened to 2 KiB, field by field. A call whose arguments are over
  1 MiB has no `input` and draws as the plain chip.
- **`view.call`:** `phase` (`running`, `answered` or `unanswered`), and
  `startedAtMs`, `finishedAtMs`, `isError`, `outputBytes` and `unanswered`, each
  of which may be null.
- **`view.record` and `view.completion`:** what the provider wrote for the call,
  or null until it arrives. Each holds the standard fields (`durationMs`,
  `outcome`, `reason`, `queuedMs`, `heldMs`, `location`) and the record
  schema's own fields, each of which may be absent.
- **`view.start`:** the start record the provider wrote when the call started
  (the record schema's own fields only), or null. Once the record arrives it
  is null again, so `needs={view.record}` still means the call has ended.
- **`view.output` and `view.detail`,** on a page only: the call's whole output
  text, and the detail the provider wrote, either of which may be null.
- **`view.media`,** on a page only: the pictures and files the call's result
  returned, each `{id, mime, bytes?, width?, height?}`. `Picture` names one by
  `id`.
- **`view.live`,** on a page only: while the call runs, the newest live output
  its provider wrote (with its `seq`), or null. It is gone once the detail
  lands.
- **`view.reads.<name>`,** on a page only: a declared read's answer. It is
  null until the answer arrives, then `{status: "ready", value}` with the
  provider's answer, or `{status: "failed", code}`. Draw a failed read as
  unavailable (a `Hint`), never as an empty result.

A call made before its provider wrote records has no record, completion,
detail, start or live output, and never gets them. Every page must still draw
it from `input` and `view.output`: what was asked and the reply as written.
`occipital-check` evaluates the page for each sample call with all of them
null and fails a page whose evaluation then fails.

**Records hold facts, details hold page data.** A record's fields take only
the tool-display contract's kinds (`code`, `id`, `label`, `integer`,
`timestamp` and the rest); a record never holds long text or a list of
records. Anything structured or long (a diff's hunks, a read's lines, a
search's groups, output) goes in the detail. Text the person should read now,
which no record holds, comes from a read: the view declares `{op, name, ids:
{from, field}}`, and when a page opens, Occipital calls `op` with the ids it
takes from the call, held to that call's session.
- **`now` and `zone`:** the time in Unix milliseconds, and the person's time
  zone.

A template sees nothing outside its own call.

## The row rules

A row is one line with fixed places: a sign, what was done, a quiet second
part, and how the call ended.

- **It starts with a `ToolHeader`,** at the top level, and at most one block
  follows it: the preview, at most three lines. The apps draw the preview only
  where the chat's settings show it, so the header says what was done and how
  it ended by itself. A row that breaks this is refused with `E_ROW_SHAPE`.
  The header may sit alone in a `Slot` (`<Slot width="fill">`), so its title
  and subtitle can read the record, such as a patch's file name, while the
  line keeps one height.
- **It shows no time.** The apps show how long a call took themselves. `Elapsed`,
  `FormatDuration`, `FormatRelative`, `now`, `view.call.startedAtMs`,
  `view.call.finishedAtMs` and the `durationMs`, `queuedMs` and `heldMs`
  fields are refused in a row with `E_ROW_TIME`, inside a `Slot` too.

A row that fails a check draws as the plain chip. The row and the page are
judged apart: a refused row doesn't refuse a usable page.

### `Slot`

A row is measured once, before it is drawn, and never changes height. So
everything that can change while the row is on screen, which is all of `view`
and `now`, is read only inside a `Slot`, a box of fixed size:

- `width`: `narrow`, `short`, `medium` or `long` (8, 12, 24 or 40 digit widths
  of the body text), or `fill` for what the row leaves. `narrow` fits a short
  status or duration, such as "Exit 127" or "12.3 s".
- `lines`: 1 to 3 lines of body text, 1 by default.
- `box`: `"code"` draws the box as a code box, the light code background,
  padded, holding exactly `lines` lines of small monospace text, such as a
  command's last output lines.
- `needs`: the value the content waits for, such as `view.record`. While it is
  null the content isn't evaluated, and the app draws the box as loading, or as
  not kept once the call is long done.

Content that doesn't fit is clipped, and text ends with "…". Content shorter
than the box follows the row's `align` across the row: in a `Card` row with
`align="center"` it is centred in the box, so it lines up with the row's other
parts. Along the row, short content starts at the box's leading edge, except in
`ToolHeader`'s status Slot, where it ends at the trailing edge, so the status
sits at the row's end. A read of `view`
or `now` outside a Slot, directly or through a named value, is refused with
`E_UNSLOTTED_READ`. `input` and `zone` may be read anywhere. Pages are measured
each time they open, so they have no such rule.

## Components

- **Rows:** `Badge`, `Styled`, `Card`, `TextContent`, `InlineCode`, `Stat`,
  `Progress`, `Divider` and `Slot`, plus three parts the app draws itself:
  - `Elapsed {start, end?}`: how long the call ran, from Unix milliseconds,
    as `m:ss` or `h:mm:ss`. While `end` is absent the app keeps it ticking.
  - `Agent {id}`: the agent's creature and name, from the app's own list.
  - `Model {id}`: the model's name in words, such as "Opus 5.5 · Anthropic".

  Each has a fixed box and cuts what doesn't fit, and an id the app doesn't
  know shows as the raw id.
- **Also in rows and pages:**
  - `ToolHeader {icon, title, subtitle?, truncate?, failed?}`: the row's first
    line, with at most one `Slot` child for the trailing status. `icon` is one
    of `edit`, `terminal`, `file`, `search`, `message`, `room`, `question`,
    `globe`, `window`, `agent`, `task`, `tool`, `checklist`, `worker`,
    `reader`, `stamp` and `memory`, which each app draws as its own symbol. The Slot takes its width first, then the icon, then the
    subtitle (at most 40% of what's left), and the title gets the rest, cut at
    its end, or in the middle with `truncate="middle"` for paths.
    `failed={true}` marks the call as failed: each app draws the icon in its
    danger tone, using no width. It only colours, so a row may read the view in
    it outside a Slot, such as `failed={(view.record.exitCode ?? 0) != 0}`.
    Null draws no mark. Write the expression so it is false while the record
    is still to come, as `?? 0` does here.
  - `ToolText {text, size?, maxLines?, font?, tone?, markdown?, width?}`:
    `TextContent` with a font (`body`, `mono` at small or default size, or
    `serif` at default or large), a `tone` for the whole block, and
    `markdown={true}` for inline Markdown: code spans, emphasis, strong,
    strikethrough, and links drawn as their label. Everything else stays
    literal. The app measures Markdown text, so `occipital-check` says "measured
    by the app" for a row that has it. In a row, `width="natural"` gives the
    text its own width instead of a share of the row, so a one-word label
    doesn't take a box made for longer text. It is placed after the row's
    Slots and cut to what they leave, and it can't be Markdown.
- **Pages:** the row components, plus `Callout`, `Table`, `CodeBlock`,
  `CardHeader`, `List`, `ListItem` and the other `tool_page` components, and:
  - `OpenItem {id, label}`: a link to an ask (`ask_`), an artifact (`art_`), a
    work item (`wi_`), the thread with another agent (`peer:` and its `agent_`
    id) or a shell the agent ran (`shell:` and the task id, while the agent's
    Shells view still lists it) that opens the app's own card or screen for
    it. Where the app can't open the item, it isn't drawn at all, so don't put
    the only words that say what happened in an `OpenItem`.
  - `Diff {hunks, path?}`: changes to a file. Each hunk is
    `{title?, oldStart?, newStart?, lines}`, and each line
    `{kind, text, marks?}` with `kind` one of `context`, `add`, `delete` and
    `plain`, and `marks` the highlighted ranges as `{start, end}` in Unicode
    scalar values. With both starts, each line shows its line numbers. Lines
    never wrap and scroll sideways, and at most 2,000 lines show. A gap
    separates the hunks drawn; an entry that isn't a hunk takes none. With
    `path`, a head above the hunks names the file, with its folder and its
    added and deleted line counts. Pass it only on a page that holds changes
    to two or more files: on a page about one file, the app's own head
    already names it.
  - `FileContent {path, text, maxLines?}`: a file's whole text, drawn the way
    the file reads. The app picks the drawing from the file's kind: a
    Markdown file formatted, with a switch to its source; a code file
    coloured by its language; anything else plain. `maxLines` caps the source
    lines shown (at most 2,000, the default). The app measures it.
  - `ShellOutput {task?}`: the live output of the shell running this page's
    call. An app that can follow that shell draws its output in the node's
    place, by the call itself or, with `task`, by the background task the call
    started. Any other reader draws the node's content instead, a column with
    no gap and measured as one, so write the content as the page should read
    without the live output, such as `Waiting for output…` while the call runs.
    A bash page passes `task={view.completion.taskId ?? view.record.taskId}`.
  - `AppPage {id}`: the page is the app's own screen for the id, which
    `OpenItem` takes too. It must be the page's only node. When the app can't
    open the id, it draws the default page with the call's input and output.

Numbers read better formatted, with the language's built-ins, which work in
rows and pages alike:

- `FormatBytes(n, digits?)`: binary units, such as "7.6 MiB" or "512 B".
- `FormatDuration(ms, "compact")`: "920 ms", "2.4 s", "1m 5s" or "2h 3m";
  `"clock"` gives "m:ss" or "h:mm:ss".
- `FormatNumber(n, digits?, grouping?)`: thousands grouped with ",".
- `FileName(path)` and `Folder(path, depth?)`: a path's last component, and
  its last `depth` folder names (2 by default) joined with `/`. A template has
  no project root, so these name a file the way a person reads it.

The tool catalog lists each component's props, types and defaults, in the
`cortexkit-occipital-lang` crate's `catalog/catalog-v1.json` and
`catalog/catalog-tool-v1.1.json`. A block component, such as `Card`, `Slot` or
`ShellOutput`, stands on its own lines.

## Checking

```text
cargo install cortexkit-occipital-registry
occipital-check <file>...
```

Each file holds one view and the input schema of its tool, as
`{"input_schema": {...}, "view": {...}}`. The command prints one line per
template that passes, with its digest, and every problem or diagnostic
otherwise, with its line and column. Occipital runs the same checks when it
fetches a view.

Add sample calls to see each row's height, as
`"samples": [{"input": {...}, "record": {...}, "completion": {...}}]`, with
`record` and `completion` optional. For each sample the command measures the
row at a phone's width (320) and a desktop's (720), before anything is written
for the call and with the sample's record and completion. The heights use
fixed text metrics (every line 20 units, every character 8), so they compare a
row with itself, not with an app. A row whose two heights differ fails, and so
does a sample record the record schema refuses.

The command exits 0 when every template and sample passes, 1 when one
doesn't, and 2 when a file can't be read.

## An example: a shell command

A row that says what the command was for and how it ended, with the command
itself as its preview:

```occipital-row
<ToolHeader icon="terminal" title={input.description ?? input.command} truncate="end" failed={view.call.isError == true}>
<Slot width="short" needs={view.record}>
<Badge text={(view.record.exitCode ?? 0) == 0 ? "Done" : "Exit " + Text(view.record.exitCode)} tone={(view.record.exitCode ?? 0) == 0 ? "success" : "danger"} />
</Slot>
</ToolHeader>

<ToolText font="mono" size="small" maxLines={2} text={input.command} />
```

And its page, which draws a call with no record from its input and its reply:

```occipital-page
<CardHeader title={input.description ?? "Shell command"} />

<CodeBlock language="bash" codeString={input.command} />

<TextContent text={view.output ?? "No output was kept."} />
```
