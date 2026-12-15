# Phone reader provider views v1

Synthetic, byte-exact captures for OCCI and CKIOS, based on `train/views-d7` at `4841f3a9058ccd7de6beaa15d11cce506ff304b9`. No browser, page, screen, or application data came from a real site or app.

## Artifact sets

There are 46 JSON payload files. Each `tool-views` filename includes its Chat Views catalog digest prefix and template revision. Each `tool-catalog_*_default` filename includes its own tool-catalog digest prefix (the reply's `generation`). The two `tool-catalog_preset-*` files are ERROR replies with no generation. JSON payloads are the exact compact bytes produced by the capture path, with no trailing newline.

### Primary: catalog 91c70fc8, template revision 10

`tool-views_primary_catalog-91c70fc8_template-revision-10_*.json` contains seven single-pin `tool.views` response bodies: four historical `browser_use` pins and three historical `computer_use` pins. The draft-7 candidate set is substituted for the publication set only inside the ignored capture test. Request validation, reply construction, and JSON encoding are the production handler's. This does not change the views served by the normal provider.

### Control: currently served catalog fca1248f, revisions 8 and 9

`tool-views_currently-served_catalog-fca1248f_template-revision-{8,9}_*.json` contains the corresponding seven response bodies from the branch's actual publication set. These are labelled separately because the revision-10 / 91c70fc8 candidates were not production-served at the source commit.

### Tool catalog replies

Chat Views reads `tool.catalog` before it keeps a view and needs its `generation` field. The `tool-catalog_*_default.json` files are the exact `tool.catalog` response bodies through the production frame dispatcher (`route.bind` then `tool.catalog`, as `tests/it/tool_catalog.rs` does). The request is the default Chat Views request with empty arguments:

```json
{"name":"tool.catalog","arguments":{}}
```

- `tool-catalog_linux_catalog-61534bd3_default.json` serves `browser_use` and `ability_use`.
- `tool-catalog_macos_catalog-ca7e7e31_default.json` serves `computer_use`, `browser_use`, and `ability_use`. This is what this Mac serves; the macOS capture admits `computer.wait` as the test stand-in for `computer_use`.

Each default reply carries a non-empty `generation` equal to its `catalog_digest`; the digest prefix in the filename is the first eight characters of that value.

Cerebellum distinguishes no head or worker presets for `tool.catalog`: a non-null outer `preset` is refused. `tool-catalog_preset-head.json` and `tool-catalog_preset-worker.json` are the exact ERROR bodies for `{"name":"tool.catalog","arguments":{},"preset":"head"}` and `"worker"` respectively. Each has code `invalid_request` and detail field `preset`, with no `generation`. The refusal is identical on Linux and macOS, so one file each covers both platforms.

### Calls and display records

The `display_primary_{browser_use,computer_use}_{finished,refused}_catalog-91c70fc8_template-revision-10_*` files cover four calls:

- `browser_use finished`: synthetic navigation, a successful terminal reply, and one successful record.
- `browser_use refused`: synthetic navigation, a held consent record, then a `consent_declined` error completion.
- `computer_use finished`: synthetic text entry in `com.example.syntheticnotes`, one successful record, and one synthetic posted input event.
- `computer_use refused`: synthetic element press in the same example app, a held consent record, then a `consent_declined` error completion.

For each call:

- `call.json` is the exact full tool-call request body used to arm display recording. Its `arguments` member is the view's `input`.
- `record.stored-display-write.json` is the exact `DisplayWrite` record bytes in cerebellum's display store.
- `record.display-record-ready.json` is the exact `display_record_ready` bus announcement payload.
- `record.display-read-request.json` is the exact request body sent through cerebellum's real management handler.
- `record.display-read-response.json` is the exact response body returned by that handler.

The two refused calls additionally have the same four `completion.*` files for their `DisplayWrite` completion. Finished calls have no completion, and none of the calls has a detail write.

The stored and `display.read` response forms contain the same JSON value. They are separate artifacts because the handler decodes the stored value and serializes the response again, so object key order can differ. Consumers requiring exact bytes must use the form appropriate to their boundary.

## Pull transport, not outbound display.write

Cerebellum does **not** send an outbound `display.write` request on this branch. It stores each `DisplayWrite`, publishes `display_record_ready`, and lets the display reader pull the value. After an announcement, OCCI's handler makes this request using the announced ID:

```json
{"name":"display.read","arguments":{"record_id":"<record_id from the announcement>"}}
```

The captured `display-read-request.json` files are concrete instances of that request. The `stored-display-write.json` name identifies the `DisplayWrite` value type, not an outbound request.

## Synthetic and private-content check

All hostnames use reserved `.test` names under `example.test`; the only app ID is `com.example.syntheticnotes`. Private-content sentinels use the prefix `SYNTHETIC_PRIVATE_`. They appear only in synthetic call arguments or synthetic tool replies, never as real user content.

The generator first proves that each sentinel is present in its synthetic input or reply, then asserts that none occurs in stored display bytes, announcements, display-read requests, or display-read responses. Record bodies retain only permitted codes, canonical synthetic origins or app IDs, counts, and timings. URL credentials, paths, queries, fragments, typed text, page text, screen text, element IDs, and intent text are absent.

## Reproduce

From the repository root on this branch, set an empty output directory and run only the explicit generators:

```sh
export CK_PHONE_READER_VIEW_OUTPUT=/path/to/empty/output
cargo test --locked -p cerebellum --lib \
  tool_provider::views::tests::draft7::export_phone_reader_provider_views \
  -- --ignored --exact
cargo test --locked -p cerebellum --lib \
  tool_display::tests::phone_reader_capture::export_phone_reader_provider_calls \
  -- --ignored --exact
# Run on Linux for the linux catalog file, and on macOS for the macos file.
# Either run also writes the identical preset refusal files.
CK_PHONE_READER_VIEW_OUTPUT=/path/to/empty/output cargo test --locked -p cerebellum --test it \
  tool_catalog::export_phone_reader_provider_catalog \
  -- --ignored
```

Capture source:

- `crates/cerebellum/src/tool_provider/views/tests/draft7.rs`
- `crates/cerebellum/src/tool_display/tests/phone_reader_capture.rs`
- `crates/cerebellum/tests/it/tool_catalog.rs`

`SHA256SUMS` lists every payload and this README. As is conventional, it does not list itself.
