# phone-reader-tool-picture-v1

A tool page that draws the picture its call returned, served through
Occipital's real handlers. Recorded by
`crates/occipital-module/src/app_reader/broca/tests/tool_picture_samples.rs`.

The provider and its view are made up for this set (writer `example`, tool
`screenshot`), because no provider's view draws `Picture` yet. Everything else
takes Occipital's real path: the view is fetched and checked like any
provider's, its records go through `display.write`, and the chat is a Broca chat
whose runner serves a tool's files as references (`tool_media_refs`).

## How a page gets its pictures

1. An exact read of the message holding the call (`session.transcript_page`
   with `messageOrdinal` or `messageId`, `fullContent: true`) lists the files
   the call's result returned under the tool part's `media`, in order:
   `{type: "file", mime, sha256, byteCount, width?, height?}`. `media` is only
   on the tool part in `parts`, never in `toolCalls`. A page row never
   carries it.
2. The app builds the page's `view.media` from that list, one item per file:
   `{id: sha256, mime, bytes: byteCount, width?, height?}`. A call whose result
   returned no file gets an empty list.
3. `Picture media` names an item's `id`. The app fetches that picture with
   `session.media` by the same `sha256`. A `Picture` whose `id` names no file
   of the call draws the app's quiet line for a missing picture.

## The chat

The person asks for two windows. The `call-shot` call's result is text plus
one 48 by 24 PNG. The `call-none` call's result is text alone. Both calls carry
the same pin.

## Files

Each sample is a request and its reply (`NN-name.request.json`,
`NN-name.json`).

| File | What it shows |
| --- | --- |
| `01-page` | The newest page. Both tool parts carry `callKey` and `schemaPin`, and neither carries `media`. |
| `02-views` | The view for the pin, from `example`, with its row and page digests and record schema. |
| `03-template-row` | The row: the window's name, and the call's outcome in a `Slot` once the record arrives. |
| `04-template-page` | The page: `Picture` naming the first item of `view.media`, or the id `none` when the call returned no file. |
| `05-records` | Both calls' records. |
| `06-exact-read-picture` | The exact read of `call-shot`: its tool part's `media` holds the PNG (`sha256` `f4b14dc3…af67`, 284 bytes, 48 by 24). The page evaluated with this `view.media` draws `Picture` with that `sha256` as `media`. |
| `07-exact-read-no-picture` | The exact read of `call-none`: no `media`. The page draws `Picture` with `media` `none`, which names no file, so the app shows its missing-picture line. |
| `08-media-thumb` | `session.media` with `size: "thumb"` for that `sha256`: a JPEG thumbnail, 48 by 24. |
| `09-media-full` | `session.media` with `size: "full"`: the PNG's bytes from offset 0, `size` 284. |

`SHA256SUMS` lists every file's digest.
