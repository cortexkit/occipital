# phone-reader-media-video-v3

A video the person attached to a message, as an app reads it to draw its tile.
`v1` showed the thumbnail read refused, and `v2` its facts and still frame. From
this set on, the page carries the facts too, on the video's file part, so an
app can size the tile when it draws the message and the still only fills it
in. Only the page (`01-newest-page.json`) and `SHA256SUMS` differ from
`phone-reader-media-video-v2`; every other file is byte for byte the same.

## On the page

A file part, and the same file in the message's `files` list, carries
`video` when Occipital reads the file as a video:

```json
{"type": "file", "mime": "video/quicktime", "sha256": "…", "size": 12345,
 "video": {"durationMs": 1000, "width": 32, "height": 64, "codec": "hevc"}}
```

- `video` holds the same facts as the thumbnail read below, with the same
  meaning, and for a given file it is always equal to the thumbnail read's.
- No `video` means the file isn't a video Occipital reads (`clip.webm` here,
  like any WebM or Matroska file), so the app draws its file chip.
- Occipital reads the facts once per file, from the video's box headers and
  the start of its movie header (at most 1 MiB), and keeps them by digest.
  A page whose read of a new video didn't finish in time carries no `video`
  for it; a later page does. A very long video whose video track comes after
  another track can have its facts past that first mebibyte, and gets no
  `video` on the page either; its thumbnail read still answers them.

## The thumbnail read

The thumbnail read is the one an app makes for a picture: `session.media` with
`size: "thumb"`. For a video it answers:

```json
{"mime": "image/jpeg", "width": 32, "height": 64, "data": "…",
 "video": {"durationMs": 1000, "width": 32, "height": 64, "codec": "hevc"}}
```

- `video` is what the video's header says: `durationMs` its length in
  milliseconds (left out when the header names none), `width` and `height` the
  size it is shown at, after its rotation, and `codec`, one of `h264`, `hevc`,
  `av1`, `vp9`, `mpeg4`, `prores` or `other`.
- `mime`, `width`, `height` and `data` are a still of the video's first key
  frame, as for a picture's thumbnail: JPEG, upright, at most 1024 pixels on
  its longest side, `data` in standard base64. They come only when a frame can
  be made; without them the reply is `{"video": …}` alone, and the app draws
  the tile without a frame.
- A file Occipital can't read as a video is refused `media_not_image`, as in
  `v1`, and the app keeps its file chip. MP4, MOV and M4V files are read; WebM
  and Matroska files are not.

Which codecs get a frame depends on the computer the chat lives on: H.264 and
HEVC on macOS, H.264 alone on Windows and Linux. So an HEVC clip, which an
iPhone records by default, reads on Windows and Linux like `05`: facts, no
frame. AV1, VP9 and the rest get no frame anywhere.

A video's file part has no `width` or `height` of its own, as in `v1`; its
shown size is in `video`.

| Files | Case |
|---|---|
| `01-newest-page` | The chat's newest page: six messages, each with text and one clip as a file part and under `files`; five carry `video`, `clip.webm` doesn't |
| `02-thumb-iphone-portrait` | `IMG_0043.MOV`: HEVC, recorded sideways and shown upright at 32×64, as an iPhone writes a portrait video. Facts and a frame |
| `03-thumb-h264` | `clip.mp4`: H.264, 64×64. Facts and a frame |
| `04-thumb-turned` | `turned.mp4`: H.264 stored at 64×32 and turned a quarter the other way, shown at 32×64. Facts and a frame |
| `05-thumb-no-decoder` | `clip-av1.mp4`: AV1. Facts alone |
| `06-thumb-webm-refused` | `clip.webm`: refused `media_not_image` |
| `07-thumb-other-codec` | `IMG_0042.MOV`, the clip `v1` used (and the one the upload samples send from a phone): a QuickTime clip in a codec no decoder here reads. Facts alone, codec `other` |
| `08-full` | `clip.mp4`'s original bytes, read whole in one piece, as in `v1` |
| `*.MOV`, `*.mp4`, `*.webm` | The clips themselves |

Every clip shows a blue picture with a red top-left quarter. The frames in this
set are that picture drawn at each clip's stored size and then turned as the
clip is shown, so the red quarter ends up top right in `02` and bottom left in
`04`. Occipital decodes the same picture from the clips; the set uses the drawn
one so its bytes are the same whichever computer wrote it.

`<name>.json` is the whole response body: `{"result": …}`, or the refusal
`{code, message}`. `<name>.request.json` is the request's `{method, params}`.
The chat is a test OpenCode 2 session (harness `opencode2`) on a runner that
declares the runner contract's `attachments` group and serves
`session.media_read`. Occipital's app reader served each request through the
same path a phone's route takes. The test
`app_reader::broca::tests::video_media_samples` in `occipital-module` serves
every request again and fails if a reply's bytes change. A refusal's `message`
is Occipital's wording; read the `code`. `SHA256SUMS` lists every file but this
README.
