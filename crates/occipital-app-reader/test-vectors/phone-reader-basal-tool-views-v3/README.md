# phone-reader-basal-tool-views-v3

Automations' tool calls, `codemode` (a program that calls tools) and `flow`
(flows listed, previewed or changed), as Chat Views serves them, now with
the words the apps use to name each call. Automations' views have no row or
page templates yet, so each call draws as the plain pill, with its record
beside it. The views and records are Automations' own recorded answers
(`basal-tool-views-v1.2`, from Automations' repository, `cortexkit/basal`). Each record went through
Chat Views' `display.write`, which asked Automations for the pin's view, and
each view through the checks Chat Views gives any fetched view.

What changed from v2: a program with a large result now counts as finished,
and the Fonso reads the rest of it with a second call of the same tool.

- `01-page` has three more calls: `program-large`, a program with a large
  result; `result-read`, a call that read on in it; and `result-missing`, a
  read that found no such result.
- The programs have a new pin, because the tool's input grew. Older pins are
  served as before.
- `02-views`: the `codemode` record schema has revision 2, with one more
  optional field, `action`. Its `templateRevision` is 2, so Chat Views replaces
  a view it already keeps, and its `summary` has a first case for reads. The
  `flow` views are v2's.
- `03-records` has the three calls' records. `action` is `read_result` for a
  read and missing for a program. A read has no `tools_called` and no `held`,
  because it ran nothing.

The chat holds the person's request and eight calls on a Model Runner chat,
each with its `callKey` and `schemaPin`: `flow-list`, `flow-enable`,
`program-failed`, `program-ok`, `program-held`, a program held for the
person, still running, and the three new ones.

| File | What it shows |
|---|---|
| `01-page` | The newest page: each call as a `tool` part with its key and pin. |
| `02-views` | `display.views` for the current `codemode` and `flow` pins and an older `flow` pin. Each has `provider: "basal"`, its `recordSchema` (`basal.codemode` or `basal.flow`), `reads`, its `templateRevision` and its `summary`, and no `row` or `page`. |
| `03-records` | `session.tool_records` for all eight calls. The flow calls' records name the `action`, and `flow-enable` also its `flow_id` and `error_code`. The programs' records say whether they were `held` and how many tools they called. `program-held` has its `held` record alone. |
| `04-records-held-completion` | The held program was withdrawn: its completion (`outcome: "error"`, `error_code: "cancelled"`, `heldMs`) arrives beside its record. |

The summaries, as the language library's `occ_chat_call_words` words a call
from its summary and record:

| Call | Kind | Words |
|---|---|---|
| `codemode`, `action` `read_result` | `read` | "Read" / "Reading", counted as result parts |
| `codemode`, every other call | `command` | "Ran" / "Running", counted as programs |
| `flow`, `action` `list` or `events` | `housekeeping` | "Checked flows" / "Checking flows" |
| `flow`, `action` `dry_run` | `read` | "Previewed" / "Previewing", counted as flows, each `flow_id` once |
| `flow`, `action` `install`, `instantiate`, `enable`, `disable` or `end` | `edit` | "Changed" / "Changing", counted as flows, each `flow_id` once |

Every outcome uses the same words; a failed or held call is marked by its
record's `outcome`. When the apps group a run of calls into one line, the
language library's chat fold names that line from these words, such as
"Ran 2 programs".

`basal_outcome` and `error_code` are Automations' own codes. The program text
and its full reply stay in the chat, not in the records. Each `.request.json`
is the request the app sent. `SHA256SUMS` lists every other file.
