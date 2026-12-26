/*
 * occipital.h: the C ABI of occipital-ffi, the static library that embeds
 * the apps' rich UI language (occipital-lang) in an app.
 *
 * This header is written by hand. It is the contract; the Rust entry points
 * in crates/occipital-ffi/src follow it, not the other way round.
 *
 * CONVENTIONS
 *
 *   Every entry point returns an int32_t status (OCC_OK or one of the codes
 *   below), except the _free functions, which return void.
 *
 *   Strings passed in are NUL-terminated UTF-8 `const char *` unless a byte
 *   length is given next to them. Byte buffers (`const uint8_t *` plus a
 *   `size_t` length) are passed to the library as they are, without UTF-8
 *   validation; a NULL buffer is allowed when its length is 0.
 *
 *   Results come back through a final `out` parameter: either `char **out`,
 *   a Rust-owned NUL-terminated JSON string, or a handle pointer such as
 *   `OccAccount **out`. An entry given a non-NULL `out` sets *out to NULL
 *   before doing any other work, so *out is never left holding an old
 *   value.
 *
 * PAYLOAD RULES (what *out holds for each status)
 *
 *   OCC_OK                      *out holds the result.
 *   OCC_REFUSED, OCC_REJECTED   *out holds an error JSON object describing
 *                               the refusal or the rejecting diagnostics
 *                               (entries with a `char **out` only).
 *   every other status          *out is NULL.
 *
 *   Entries whose *out is a handle (occ_account_new, occ_reply_new) cannot
 *   carry error JSON there, so they leave *out NULL on every non-OK status.
 *
 *   Error JSON is {"error": "refused", "refused": {"kind": ...}} for
 *   OCC_REFUSED, where kind is "aggregate" (with the exhausted "scope":
 *   "interface", "reply", "chat" or "app"), "scope" (an account of the wrong
 *   scope: "handle" is the role it was passed for, "actual" its scope),
 *   "unit_fuel", "reservation" (with a "reason"), "arithmetic_overflow",
 *   "missing_retention" or "unsupported_mode"; and
 *   {"error": "rejected", "diagnostics": [diagnostic...]} for OCC_REJECTED.
 *
 * OUTPUT JSON
 *
 *   A reply revision is {"id", "provisional", "tree", "literals": [span...],
 *   "diagnostics": [diagnostic...], "plain_text", "readable_text"}; a source
 *   span is {"line", "column", "endLine", "endColumn"}. "plain_text" is the
 *   language's plain-text export, for copying and accessibility.
 *   "readable_text" is what to draw for a reply whose catalog digest the app
 *   doesn't hold: the same export with a table as its rows (header first,
 *   cells tab-separated, at most 200 rows) and a badge as its bare label. A
 *   provisional revision's "plain_text" is empty, and its "readable_text" is
 *   the words streamed so far, an empty line between blocks. In a provisional
 *   revision's tree each component also has "key", the byte offset where its
 *   tag starts in the reply, which stays the same while its body grows, and
 *   "open", true while it is a block whose closing tag hasn't arrived; its
 *   children are then its body so far. A provisional component carries only
 *   plain props (text, numbers, booleans, choices, sizes, lists of those):
 *   a handle, snapshot, address, action, binding or node arrives only with
 *   the stored reply, even a required one (an ImageGroup's "images"). The
 *   measure entry points still size such a component, so draw it as a
 *   placeholder of that height until the stored reply replaces it.
 *
 *   A measurement is {"height", "key", "known_work_visits", "reservation",
 *   "boxes", "row_frame"}. A height is {"known": "<decimal>"} or
 *   "prose_deferred". "key" is the layout key {"instance_epoch", "revision",
 *   "state_hash", "width", "content_size_category", "catalog_digest",
 *   "layout_version", "network", "placement"}. "reservation" is "deferred"
 *   or {"abort": "<code>"}. Each box is {"path", "height", "width",
 *   "state"}, with state "ready", "loading", "held", "unavailable" or
 *   {"error": "<code>"}. "row_frame" is null or {"baseline", "height",
 *   "clipped"}.
 *
 * TREE JSON (the language spec's §14.3 tree ABI; this library is its
 * reference encoder)
 *
 *   The root is {"m": "root", "k": [block...]}. A component is
 *   {"c": name, "p": {props}, "k": [child...]}, with the props in the tree's
 *   order (source order, then bindings) and unique keys. An error cell is
 *   {"c": name, "e": code}, an inline error marker {"e": code}, text
 *   {"t": text} and a reference chip {"r": "7"}. A Markdown node is
 *   {"m": kind, ..., "k": [child...]}, with kind p, h (with "level"), hr,
 *   codeblock (with "lang" and "text"), code (with "text"), quote, list
 *   (with "ordered", and "start" when ordered), item, task (with
 *   "checked"), table, thead, row, cell, em, strong, del, link (with
 *   "href", the destination as written, "title" and "image"), softbreak or
 *   br.
 *
 *   A prop value is null, a boolean, a string or an array (a list) as
 *   itself, or an object with one member naming its kind:
 *   {"number": "<decimal>"}, {"record": {fields in order}}, {"node": node},
 *   {"action": [{"op": "set"|"reset"|"refresh"|"load_more"|"compose"|
 *   "open", "args": [value...]}...]}, {"snapshot": {"record_id", "state",
 *   "value"}} ("value" absent when nothing was parsed), {"handleRecord": id},
 *   {"site": {"name"}}, {"binding": {"state": "$name", "type"}} or
 *   {"error": code}.
 *
 *   Tree JSON passed in decodes closed like every envelope, and every text
 *   value in it (names, text, prop keys and string values) is sanitized
 *   again as display text. Nesting deeper than 128 JSON
 *   levels is OCC_INVALID_ARGUMENT.
 *
 * INPUT RULES
 *
 *   A NULL required pointer, a JSON parameter that is not valid UTF-8, a
 *   JSON parameter that does not parse, and a JSON envelope with a member
 *   it does not define or without a member it requires all return
 *   OCC_INVALID_ARGUMENT. Envelopes are
 *   closed: unknown members are an error, never ignored. The one exception
 *   is occ_call_view, which takes a call as it was recorded. Decimals in JSON
 *   are canonical decimal strings (such as "390" or "12.5"), byte strings
 *   are base64 strings, and enumerations are lower-case strings.
 *
 * OWNERSHIP
 *
 *   Every string returned through `char **out` is owned by the library and
 *   must be freed exactly once with occ_string_free. Every handle must be
 *   freed exactly once with its own _free function. Passing NULL to any
 *   _free function, including occ_string_free, does nothing; this is the
 *   only place a NULL pointer is accepted where an object is expected.
 *
 *   A reply session holds its own reference to each account it was created
 *   with, so an account handle may be freed while sessions created from it
 *   are still in use.
 *
 * THREAD RULES
 *
 *   A reply session (OccReply) has one caller at a time: calls on the same
 *   session must not overlap, although successive calls may come from
 *   different threads. Account handles (OccAccount) may be shared across
 *   threads and used by concurrent calls. A handle may only be freed after
 *   every call that uses it has returned. Every other entry point may be
 *   called from any thread, except from inside a metrics callback (see
 *   OccMetrics).
 *
 * PANICS
 *
 *   No panic crosses this boundary. Every entry point that returns a
 *   status catches a panic in the library and returns OCC_PANIC, with *out
 *   NULL where it has an `out`; the void _free functions catch a panic and
 *   discard it. Either way the process keeps running. After OCC_PANIC on a
 *   session, free the session rather than keep using it.
 */

#ifndef OCCIPITAL_H
#define OCCIPITAL_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* ------------------------------------------------------------------------
 * Status codes
 * --------------------------------------------------------------------- */

/* Success. *out holds the result. */
#define OCC_OK 0

/* A required pointer was NULL, a JSON parameter was not valid UTF-8 or did
 * not parse, an envelope had an unknown or missing member, or a value was
 * out of its documented range (such as an unknown account scope).
 * *out is NULL. */
#define OCC_INVALID_ARGUMENT 1

/* An account or limit refused the work. *out holds the refusal as an
 * error JSON object (NULL for handle-returning entries). */
#define OCC_REFUSED 2

/* The library rejected the input with diagnostics. *out holds the
 * diagnostics as an error JSON object. */
#define OCC_REJECTED 3

/* A metrics callback returned NaN, a negative value, an infinity or a value
 * outside the decimal range, or the library could not measure the tree (a
 * tree that breaks a catalog shape, or a component the app measures
 * itself). The measurement was discarded and no session state changed.
 * *out is NULL. */
#define OCC_MEASURE_ERROR 4

/* The library panicked. The panic was caught and the process is still
 * running. *out is NULL. */
#define OCC_PANIC 5

/* The call is not allowed in the session's current state: finishing a
 * reply twice, sending an event before finishing, and the other session
 * state errors. *out is NULL. */
#define OCC_SESSION_STATE 6

/* An internal error in the library (a broken invariant reported as an
 * error instead of a crash). *out is NULL. */
#define OCC_INTERNAL 7

/* ------------------------------------------------------------------------
 * Account scopes for occ_account_new
 * --------------------------------------------------------------------- */

/* One account per chat window, shared by every reply in that window. */
#define OCC_SCOPE_CHAT 0

/* One account per app process, shared by all rich UI in the app. */
#define OCC_SCOPE_APP 1

/* ------------------------------------------------------------------------
 * Opaque types
 * --------------------------------------------------------------------- */

/* A shared chat or app account that every rich UI instance reserves work
 * from. Thread-safe. */
typedef struct OccAccount OccAccount;

/* One streaming reply session. One caller at a time. */
typedef struct OccReply OccReply;

/* One chat's fold: its items, its calls' words and its settings. One caller
 * at a time. */
typedef struct OccChatFold OccChatFold;

/* One chat as an app holds it and draws it. One caller at a time; it may move
 * between threads. */
typedef struct OccChatFollow OccChatFollow;

/* ------------------------------------------------------------------------
 * Text metrics callbacks
 * --------------------------------------------------------------------- */

/*
 * The platform text measurements layout needs. `ctx` is passed back to
 * every callback unchanged. Lengths are in points.
 *
 * `style` is the text style ordinal:
 *   0 Body, 1 Subheadline, 2 Footnote, 3 Caption1, 4 Headline,
 *   5 Title2, 6 Title3, 7 Mono, 8 MonoFootnote, 9 Serif (the app's serif
 *   at body size), 10 SerifTitle3 (the app's serif at Title3 size).
 *
 * `text` is UTF-8 of `len` bytes and is not NUL-terminated.
 *
 * l   returns the height of one line in `style`.
 * t   returns the height of `text` wrapped to `width`, cut at `max_lines`
 *     lines; `max_lines` is -1 for no limit.
 * tw  returns the width of `text` set on one line.
 *
 * Each returned double is rounded up to 10^-6 pt, so measured text is
 * never shorter than drawn text. NaN, a negative value, an infinity or a
 * value outside the decimal range makes the measuring entry return
 * OCC_MEASURE_ERROR. Callbacks must never call back into this library.
 * A NULL table or a NULL callback is OCC_INVALID_ARGUMENT.
 */
typedef struct OccMetrics {
    void *ctx;
    double (*l)(void *ctx, int32_t style);
    double (*t)(void *ctx, const char *text, size_t len, int32_t style,
                double width, int32_t max_lines);
    double (*tw)(void *ctx, const char *text, size_t len, int32_t style);
} OccMetrics;

/* ------------------------------------------------------------------------
 * Version
 * --------------------------------------------------------------------- */

/*
 * The version descriptor of what this library implements, as JSON:
 *   {"executionDialect": "1.0",
 *    "catalog": {"version": "...", "digest": "<hex>", "layout": "..."},
 *    "toolCatalog": {"version": "1.1", "digest": "<hex>", "layout": "...",
 *                    "aliases": ["<hex>", ...]}}
 * `catalog` is the embedded catalog: `digest` is its digest and `layout`
 * its layout version. A stored reply whose rich UI stamp names `digest`
 * draws with this catalog; one naming any other digest draws as plain
 * Markdown. Either catalog may carry `aliases`, earlier digests that name
 * it too; the member is left out when there are none, as for `catalog`.
 * `toolCatalog` is the catalog tool templates name: a template whose
 * `catalog.digest` is "sha256:" followed by its `digest` or one of its
 * `aliases` is for this library; one naming any other digest is not. Its
 * aliases are earlier digests of the tool catalog, which it only grew from
 * (the narrow Slot width), so a template naming one draws as it always did.
 */
int32_t occ_version(char **out);

/* ------------------------------------------------------------------------
 * Accounts
 * --------------------------------------------------------------------- */

/*
 * A fresh account: `scope` is OCC_SCOPE_CHAT (0) or OCC_SCOPE_APP (1). Any
 * other scope returns OCC_INVALID_ARGUMENT. Free with occ_account_free.
 */
int32_t occ_account_new(int32_t scope, OccAccount **out);

/* Frees an account handle. NULL does nothing. */
void occ_account_free(OccAccount *account);

/* ------------------------------------------------------------------------
 * Reply sessions
 * --------------------------------------------------------------------- */

/*
 * A session for one reply under the reply profile and the embedded
 * catalog. `stamp_json` is {"dialect": "..."}; `layout_json` is
 * {"width", "content_size_category", "network": "yes"|"no"|"unknown",
 *  "placement": "row"|"page"}. `chat` and `app` are the shared accounts
 * the reply reserves from; the session keeps its own references to them.
 * An account that refuses the session (exhausted, or `chat` and `app` not
 * a chat and an app account) is OCC_REFUSED, with *out NULL. Free with
 * occ_reply_free.
 */
int32_t occ_reply_new(const char *stamp_json, const char *layout_json,
                      const OccAccount *chat, const OccAccount *app,
                      OccReply **out);

/*
 * Feeds streamed reply bytes, passed to the library unvalidated: a UTF-8
 * sequence may be split across calls and the finish tail. *out is the
 * provisional revision JSON, or JSON `null` when nothing visible changed or
 * a long reply grew too little for a new picture; a later call or the finish
 * then brings those bytes. After the reply is finished this is
 * OCC_SESSION_STATE.
 */
int32_t occ_reply_chunk(OccReply *reply, const uint8_t *bytes, size_t len,
                        char **out);

/*
 * Feeds the final bytes and finishes the reply with the records stamped at
 * store time. `records_json` is
 * {"references": {"N": ReferenceRecord}, "handles": [HandleRecord]}, both
 * required; N is written canonically ("7", not "07"). *out is the
 * authoritative revision JSON. Finishing twice is OCC_SESSION_STATE.
 */
int32_t occ_reply_finish(OccReply *reply, const uint8_t *tail, size_t len,
                         const char *records_json, char **out);

/*
 * Delivers a late host event to a finished reply. `event_json` is one
 * event, tagged by "kind":
 *   {"kind": "snapshot", "reference": N, "result": {"ok": "<base64>"}}
 *     or with "result": "failed" for a failed fetch;
 *   {"kind": "handle_availability", "record_id": "...", "available": bool};
 *   {"kind": "account_release"};
 *   {"kind": "layout", "layout": layout_json}.
 * There is no measure_complete event: occ_reply_measure delivers
 * measurements. *out is the resulting revision JSON, or JSON `null` when
 * nothing changed. An event other than "layout" before the reply is
 * finished is OCC_SESSION_STATE.
 */
int32_t occ_reply_event(OccReply *reply, const char *event_json, char **out);

/*
 * Measures the session's current candidate revision under `layout_json`
 * with `metrics`. Only a successful measurement is delivered to the
 * session, which commits it when `layout_json` is the session's current
 * layout. *out is the measurement JSON. A session with no revision yet is
 * OCC_SESSION_STATE.
 */
int32_t occ_reply_measure(OccReply *reply, const char *layout_json,
                          const OccMetrics *metrics, char **out);

/* Frees a reply session. NULL does nothing. */
void occ_reply_free(OccReply *reply);

/* ------------------------------------------------------------------------
 * Measurement
 * --------------------------------------------------------------------- */

/*
 * Measures one component node of `tree_json` (tree JSON) as a one-block
 * tree. `path_json` is a non-empty JSON array of child indices: the first
 * picks one of the root's blocks, each later one a child ("k") of the node
 * before. A path that names no node, or a node that is not a component, is
 * OCC_INVALID_ARGUMENT. *out is the measurement JSON. A tree measured
 * outside a session has layout key instance epoch 0, revision 0 and an
 * empty state hash.
 */
int32_t occ_measure_block(const char *tree_json, const char *path_json,
                          const char *layout_json, const OccMetrics *metrics,
                          char **out);

/* Measures several components after decoding the tree once. `paths_json`
 * is an array of non-empty child-index arrays, as for occ_measure_block.
 * *out is an array in request order (duplicates included, [] gives []):
 * each entry is {"measurement": <single-block measurement>} or
 * {"status": <single-block error code>}. A malformed tree, paths list,
 * layout or metrics table fails the whole call and leaves *out NULL. */
int32_t occ_measure_blocks(const char *tree_json, const char *paths_json,
                           const char *layout_json, const OccMetrics *metrics,
                           char **out);

/* Measures a whole tree (tree JSON), as occ_measure_block measures one
 * block. *out is the measurement JSON. */
int32_t occ_measure_tree(const char *tree_json, const char *layout_json,
                         const OccMetrics *metrics, char **out);

/* ------------------------------------------------------------------------
 * Programs
 * --------------------------------------------------------------------- */

/*
 * Checks program source bytes and runs the trial evaluation (language spec
 * §12.2). Invalid UTF-8 is repaired and reported as a W_ENCODING
 * diagnostic, not rejected. A NULL `src` is allowed when `len` is 0.
 *
 * `ctx_json` is {"context": context, "host": host}; "host" may be left
 * out, and then the default host values are used (network true, now "0",
 * zone "UTC", no data and no snapshots).
 *
 *   context is {"profile": "reply"|"show_ui"|"tool_row"|"tool_page",
 *     "execution_dialect", "catalog": "1.0"|"1.1", "registry": {name:
 *     operation}, "tool": null or {"input", "view", "truncated",
 *     "truncated_fields"}, "show_ui": {"title", "summary", "data_format",
 *     "data_columns"}, "references": {"N": ReferenceRecord}, "handles":
 *     [HandleRecord]}, every member required but "catalog". "catalog" is the
 *     catalog version the program names: "1.1", the tool catalog, for a tool
 *     template, and "1.0" when left out.
 *   host is {"network": bool,
 *     "now": "<canonical decimal ms since the Unix epoch>", "zone",
 *     "data": null or {"record_id", "record": ReferenceRecord,
 *     "bytes": null or "<canonical base64>"},
 *     "snapshots": {"N": "<canonical base64>"}}, every member required.
 *
 * A completed check returns OCC_OK even when it found error diagnostics;
 * *out is the check result JSON {"ok", "language", "executionDialect",
 * "approvalChecked", "requires", "diagnostics", "omitted", "trial":
 * {"fuel", "nodes", "outcome"}}. A check refused by an account is
 * OCC_REFUSED, and a host value that cannot become a language value is
 * OCC_INVALID_ARGUMENT.
 */
int32_t occ_program_check(const uint8_t *src, size_t len, const char *ctx_json,
                          char **out);

/*
 * Checks a tool template (profile "tool_row" or "tool_page", catalog
 * "1.1") as occ_program_check does, then evaluates it once with the
 * context's "tool" input and view and the host's now and zone. A tool
 * template declares no sites, so one evaluation is all a row or page needs;
 * evaluate again when the view changes.
 *
 * *out is {"tree": tree JSON or null, "diagnostics", "outcome"}, where
 * "outcome" is "ok" or the abort that stopped the evaluation, as in the
 * check result's trial; an aborted evaluation has a null tree and is still
 * OCC_OK. A template with an error diagnostic is OCC_REJECTED with its
 * diagnostics, and any other profile is OCC_INTERNAL.
 */
int32_t occ_template_evaluate(const uint8_t *src, size_t len,
                              const char *ctx_json, char **out);

/* ------------------------------------------------------------------------
 * Text references
 * --------------------------------------------------------------------- */

/*
 * Finds the issue, pull request and @NAME mentions in `text` (`len` bytes of
 * UTF-8, the Markdown source the app is about to draw), so the app can draw
 * them as links and chips without changing the text. The rules are those of the
 * cortexkit-occipital-refs crate (its README); "rules" in the answer is
 * their version.
 *
 * `project_json` is the project record core serves beside the text's agent,
 * passed as it arrived (members other than "repository" are ignored), or
 * JSON null for text with no project, such as a room post by the person.
 *
 * *out is {"rules": 3, "references": [{"start", "end", "kind", "target"}]},
 * in text order, none overlapping. "start" and "end" are UTF-8 byte offsets
 * into `text`. "kind" is "issue" or "repository_issue", whose "target" is
 * the URL, or "mention", whose "target" is the name after the "@" as typed:
 * draw a chip when it matches, without regard to case, an agent, the
 * person's name or "all", and plain text otherwise. Draw a kind you don't
 * know as plain text. Text that is not
 * UTF-8 is OCC_INVALID_ARGUMENT.
 */
int32_t occ_text_references(const uint8_t *text, size_t len,
                            const char *project_json, char **out);

/* ------------------------------------------------------------------------
 * Facts
 * --------------------------------------------------------------------- */

/*
 * Words one fact a module reports, such as a fact in a command's preview,
 * so both apps draw it alike. `fact_json` is the fact as the module sent it:
 * {"label", "value", "unit"?, "noun"?, "approx"?, "tone"?} for a number,
 * or {"label", "state", "progress"?} for a state. The rules are those of
 * the cortexkit-occipital-lang crate's format_fact.
 *
 * *out is {"label", "text", "tone"}, such as {"label": "Removes", "text":
 * "about 18k tokens", "tone": "neutral"}, where "tone" is one of
 * neutral, info, success, warning, danger. A fact the rules refuse answers
 * {"error": "fact_malformed" | "fact_conflict" | "fact_range"}, and the
 * app shows it as missing. Text that is not JSON is OCC_INVALID_ARGUMENT.
 */
int32_t occ_format_fact(const char *fact_json, char **out);

/*
 * Words one fact on a tool page, so both apps show and leave out the same
 * facts. `request_json` is {"fact": {"value", "unit"?, "detail"?, "label"?},
 * "title"?}: the Fact node's props as its template evaluated them (the
 * label is set aside) and the page's title.
 *
 * *out is {"text"}: text as written, a number as a count ("2,048") or, with
 * unit "bytes", a size ("2 KiB"), true and false as "Yes" and "No", and a
 * list joined with ", ". It is {"text": null} when the page leaves the fact
 * out: a null value, empty text, an empty list, or words that repeat the
 * title on a fact with no detail. Text that is not such a request is
 * OCC_INVALID_ARGUMENT.
 */
int32_t occ_format_page_fact(const char *request_json, char **out);

/*
 * Words a module's recurring schedule in the person's own clock, so both
 * apps draw it alike. `schedule_json` is the schedule as the module sent it,
 * each with "time_zone" (an IANA name): {"every": "hour", "minute"},
 * {"every": "day", "at": "HH:MM"}, {"every": "week", "days", "at"}
 * (days Monday first), or {"cron"} when none of those can express it.
 * `shift_minutes` is the device's UTC offset minus the offset of the
 * schedule's time_zone, both now, in minutes (at most 26 hours either way);
 * the app computes it from the zone name, and 0 words it as given.
 *
 * *out is {"text"}, such as {"text": "Mondays and Thursdays at 09:30"},
 * "Weekdays at 04:30", "Every day at 06:00" or "Every hour at :15". A
 * cron-only schedule answers {"error": "schedule_unworded"} and any other
 * shape {"error": "schedule_malformed"}; the app shows its own fallback,
 * such as the cron text. Text that is not JSON is OCC_INVALID_ARGUMENT.
 */
int32_t occ_format_schedule(const char *schedule_json, int32_t shift_minutes,
                            char **out);

/* ------------------------------------------------------------------------
 * Chat levels and stretches
 *
 * The rules of the cortexkit-occipital-lang crate's `chat` module, so a chat
 * reads the same on the phone and the desktop at every level of detail.
 * --------------------------------------------------------------------- */

/*
 * *out is the level table: {"kinds", "levels", "stretches", "widths",
 * "default_level"}: the kinds of things a chat holds, each level of detail
 * with how it shows each kind, and the level a new chat opens with.
 */
int32_t occ_chat_levels(char **out);

/*
 * The items of one row. `row_json` is the row as Chat Views serves it, with
 * "turnFinal": true when Chat Views' `turnEnds` names it, and `facts_json`
 * {"turnSaid"?: bool, "answersAsk"?: bool}: the row's entry in Chat Views'
 * `turnSaid` map (absent while undecided), and the row is a wake whose
 * record holds the person's answer to an ask. A row speaks in text when its
 * "replyMethod" is "text", or when it has none, ends its turn and
 * "turnSaid" is false; each of its text parts with words is then "final",
 * and one with no words gives no item. Another row's text parts are
 * "commentary".
 *
 * *out is a list of {"id", "kind", "messageId", "call"?, "of"?}. "kind"
 * is person, handOff, say, ask, askAnswer, final, turnEnd, thinking,
 * commentary, call, arrival, ride, queued, unreadable or gap; a row gives
 * all but ride, queued and gap, which the app makes itself ("of" is a
 * ride's call key). "call" is {"key", "tool", "failed", "running",
 * "startedAtMs"?, "finishedAtMs"?}. An item's "id" stays the same when a
 * live block becomes its stored part and when older pages are added.
 */
int32_t occ_chat_items(const char *row_json, const char *facts_json,
                       char **out);

/*
 * A call's words. `request_json` is {"tool", "summary"?, "record"?,
 * "start"?}: the call's view's "summary" as display.views serves it, and its
 * record, or its start record while it has none.
 *
 * *out is {"kind", "verb", "now", "one"?, "many"?, "same"?, "what"?,
 * "whatMore"?}. "kind" is command, edit, read, worker, message,
 * housekeeping or other. A call no summary case holds for is other, worded
 * "Used <tool>".
 */
int32_t occ_chat_call_words(const char *request_json, char **out);

/*
 * The moving line. `words_json` is the running call's words, or JSON null
 * while no call runs. *out is {"now", "what"?}: "Reading" and
 * "display.rs and 2 more", or "Thinking".
 */
int32_t occ_chat_moving_line(const char *words_json, char **out);

/*
 * Which `say` messages show no quote. `messages_json` is the messages the
 * app holds, in chat order: [{"id", "person"?, "messageId"?, "quotes"?}],
 * the person's own messages and those that quote one. A message quoting the
 * person's latest message before it shows no quote, unless several messages
 * quote that one. *out is the hidden messages' ids as a JSON list. Call it
 * again when a stored `say` message or its record arrives, or an older page
 * joins.
 */
int32_t occ_chat_hidden_quotes(const char *messages_json, char **out);

/*
 * A fold for one chat, empty, under `settings_json`: {"kinds": {<kind id>:
 * {"show", "group", "short"}}, "stretches": "hidden" | "collapsed" |
 * "older" | "open"}. Free it with occ_chat_fold_free.
 */
int32_t occ_chat_fold_new(const char *settings_json, OccChatFold **out);

/*
 * Applies `change_json`, each member optional and applied in this order:
 * "replace" (the whole chat's items), "prepend" (an older page's items),
 * "rekey" ({"liveID", "messageID"}, a reply renamed when stored),
 * "messages" ([{"messageId", "items"}], rows whose items changed or
 * arrived), "append" (queued messages, rides), "remove" (item ids),
 * "words" ({<call key>: words}), "settings", "working" (bool) and
 * "reachesStart" (bool: the first item held is the chat's first).
 *
 * *out is {"from", "entries", "renamed"?}: the chat's entries from position
 * "from" on, which replace the app's from there. An entry is {"type":
 * "item", "id"}, {"type": "apart", "id", "items"} or {"type": "stretch",
 * "id", "how", "newest", "working", "items", "phrases", "failed",
 * "arrivals", "firstMs"?, "lastMs"?, "startHeld"}; "how" is line, open or
 * full. "renamed" is [{"from", "to"}]: stretches whose id changed, so the
 * app moves the person's open or shut choice.
 */
int32_t occ_chat_fold_update(OccChatFold *fold, const char *change_json,
                             char **out);

/* Frees a fold. NULL does nothing. */
void occ_chat_fold_free(OccChatFold *fold);

/* ------------------------------------------------------------------------
 * A tool call's page
 *
 * What the page of an opened tool call shows, by the same builders in every
 * app: cortexkit-occipital-call-view. Its readme lists every member of the
 * call and every part of the answer, and its tests/calls has a call and its
 * answer for each tool.
 * --------------------------------------------------------------------- */

/*
 * What to show for one call. `call_json` is the call and, beside it, what
 * the app knows: {"tool", "input"?: {"text"?, "bytes"?, "shortened"?},
 * "output"? (the same), "status"?, "isError"?, "unanswered"?,
 * "startedAtMs"?, "finishedAtMs"?, "media"?, "record"?, "completion"?,
 * "detail"?, "runs"?, "counted"?, "author"?, "authorId"?, "readingWhole"?,
 * "shell"?, "now", "zone": {"now", "at"} (minutes east of UTC now and when
 * the call started), "names"?: {<agent id>: name}, "page"?: "none" |
 * "reading" | "drawable", "builderFirst"?}. This envelope is open: a member
 * that is unknown, missing or of another type says nothing and is no error,
 * and a tool nobody knows shows its plain fields. Only a text that isn't
 * JSON is OCC_INVALID_ARGUMENT.
 *
 * *out is {"show": "view", "view": {"head"?, "action"?, "parts"}},
 * {"show": "page"} (draw the page of the tool's own module), {"show":
 * "reading"} (wait: a read that is due decides) or {"show": "nothing"}. Each
 * part names its "kind"; skip a kind you don't know, or draw its "plain" if
 * it has one. Byte offsets are UTF-8.
 */
int32_t occ_call_view(const char *call_json, char **out);

/* ------------------------------------------------------------------------
 * A chat
 *
 * What an app holds of one chat and what it asks for, by the rules of the
 * cortexkit-occipital-chat-list crate. The app says what happened, and does
 * what the answer says.
 * --------------------------------------------------------------------- */

/*
 * The most bytes session.enqueue_user_message takes: the whole request body as
 * JSON, {method, params} with its escapes. An older Chat Views takes 65536; a
 * refusal for size names its limit as detail.maxBytes.
 */
#define OCC_CHAT_MAX_SEND_BYTES 1048576

/*
 * A chat the app holds nothing of, or what it kept of it: `kept` from
 * occ_chat_follow_keep. Bytes that another version of the library wrote read as
 * nothing. `limits_json` is {"read", "ahead", "held"}, all in entries: how
 * many one answer has at most, how near the screen's edge may come to what
 * isn't held before it is asked for, and how many stay in memory. Free it with
 * occ_chat_follow_free.
 */
int32_t occ_chat_follow_new(const uint8_t *kept, size_t len, const char *limits_json,
                     OccChatFollow **out);

/*
 * Takes in what happened. `body` is what a notice or an answer brought, as it
 * came, and `now_ms` a clock that goes on while the device sleeps.
 * `event_json` is one of:
 *
 *   {"shows": {"view": "full"|"simple", "atEnd"?: bool, "between"?: [id, id]}}
 *              what the screen shows from now on: the first and the last entry
 *              in sight. For a fold at the top, name the oldest entry under it,
 *              and for one at the bottom the newest. "atEnd" says that the
 *              screen stands at the chat's end and goes along when more comes.
 *              It names what it has in sight all the same, so that a gap there
 *              closes. Leave "between" out until the screen has shown any entry;
 *              it then counts as one at the end. The same again is no change, so
 *              an app may say it after each drawing.
 *   "leaves"   the chat isn't on the screen any more.
 *   {"rests": entries}     nobody has looked at the chat for a while: about so
 *              many entries stay, the newest ones and those around the place
 *              that was shown last. It does nothing while the screen shows the
 *              chat, and an app may say it again.
 *   {"watch": bool}        whether the chat may have a watch.
 *   {"connection": bool}   the app's connection came or went.
 *   {"find": {"entry": id} or {"message": id} or {"call": key}}   a place to go to.
 *   {"notice": ask}        a watch sent `body`. The first is its opening.
 *   {"ended": {"ask", "failure"?}}    a watch ended, or never opened.
 *   {"answer": ask}        a read was answered with `body`.
 *   {"failed": {"ask", "failure"}}    a read failed.
 *   "tick"     the time that "wakeAtMs" named has come.
 *
 * A failure is {"refused": {"code", "message", "detail"?}}, "routeDead" or
 * {"other": a line for the log}.
 *
 * *out is {"drop"?, "asks"?, "found"?, "wakeAtMs"?, "log"?, "drawing"?}:
 *
 *   "drop"      asks nobody needs any more: close these watches.
 *   "asks"      [{"ask", "need", "watch", "method", "members"}], most needed
 *               first ("need" is onScreen, near or later). Call `method` with
 *               the members and the chat's own session and harness.
 *   "found"     what became of the last "find": {"here": id}, "gone" or
 *               {"failed": failure}.
 *   "wakeAtMs"  send "tick" at this time. It replaces the one before.
 *   "log"       lines for the app's log.
 *   "drawing"   {"view", "cut"?, "runs", "chat"?, "trouble"?, "refused"?},
 *               when something is to be drawn:
 *
 *     "view"    the view the rows are in. After a change it stays the old one
 *               until the new one is held.
 *     "cut"     {"from", "gone", "rows"}: "gone" of the app's rows, from the
 *               row "from" on, become "rows". A row is {"entry": entry},
 *               {"same": i} (the old row i as it is) or {"same": i, "more":
 *               text} (the old row i with these words behind its text).
 *               Absent when no row looks different.
 *     "runs"    [{"rows", "old", "stretch"}]: the rows from the first to the
 *               last, in runs with something missing between them.
 *     "chat"    the entry of the chat's own state, when it changed.
 *     "trouble" the failure for which nothing new comes at the moment.
 *     "refused" the failure that says no app may read the chat.
 */
int32_t occ_chat_follow_handle(OccChatFollow *chat, const char *event_json,
                        const uint8_t *body, size_t len, uint64_t now_ms,
                        char **out);

/*
 * What to keep of the chat on disk: the newest entries, at most
 * `most_entries` and at most about `most_bytes`. Empty when there is nothing
 * to keep.
 */
int32_t occ_chat_follow_keep(OccChatFollow *chat, size_t most_entries, size_t most_bytes,
                      char **out);

/* Frees a chat. NULL does nothing. */
void occ_chat_follow_free(OccChatFollow *chat);

/* ------------------------------------------------------------------------
 * Strings
 * --------------------------------------------------------------------- */

/* Frees a string returned through `char **out`. NULL does nothing. */
void occ_string_free(char *s);

/* ------------------------------------------------------------------------
 * Test hooks
 *
 * Present only in builds with the crate's non-default `test-hooks` feature,
 * never in the shipped archive. Define OCC_TEST_HOOKS to declare them.
 * --------------------------------------------------------------------- */

#ifdef OCC_TEST_HOOKS

/* Panics inside the library and returns OCC_PANIC with the process alive. */
int32_t occ_test_force_panic(void);

/*
 * Decodes `layout_json` exactly as the layout parameters of the entries
 * above do, and returns the decoded layout re-encoded as canonical JSON.
 */
int32_t occ_test_decode_layout(const char *layout_json, char **out);

#endif /* OCC_TEST_HOOKS */

#ifdef __cplusplus
}
#endif

#endif /* OCCIPITAL_H */
