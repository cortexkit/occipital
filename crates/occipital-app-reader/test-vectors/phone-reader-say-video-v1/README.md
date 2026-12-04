# phone-reader-say-video-v1

A video an agent sends with `say`, as an app reads it to draw its tile, the
same tile as a video the person attaches (`phone-reader-media-video-v3`).

Prefrontal stores each file `say` sends and its message record names it in the
`message` part's `media`:

```json
{"kind": "file", "artifact": "art_00000000000000a1", "mime": "video/mp4",
 "byteCount": 1852, "name": "clip.mp4",
 "video": {"durationMs": 1000, "width": 64, "height": 64, "codec": "h264"}}
```

- `video` holds the facts a video's file part carries in
  `phone-reader-media-video-v3`, with the same meaning, read once per artifact
  from the start of the video's header through prefrontal. No `video` means
  the file isn't a video Occipital reads (`clip.webm` and `notes.pdf` here), so
  the app draws the file. A page whose read of a new file didn't finish in time
  carries no `video` for it; a later page does.
- The still is `session.media` with `size: "thumb"`, naming the `artifact` and
  the `messageId` of the message that sends it in place of `sha256`:

  ```json
  {"session": "alfonso:head", "artifact": "art_00000000000000a1",
   "messageId": "m2", "size": "thumb"}
  ```

  It answers as the thumbnail read on the person's video does: the facts as
  `video`, and a still of the first key frame beside them when one can be
  made. Occipital reads that message and serves only a file it sends, as a
  runner serves only a digest its chat names. `size: "full"` isn't served for
  an artifact; the app reads the file's bytes from prefrontal.

| Files | Case |
|---|---|
| `01-newest-page` | The chat's newest page: the person's message, then two `say` messages. `m2` sends `clip.mp4` (H.264) and `clip-av1.mp4` (AV1), both with `video`; `m4` sends `clip.webm` and `notes.pdf`, neither with `video` |
| `02-thumb-h264` | `clip.mp4`: its facts and a still |
| `03-thumb-no-decoder` | `clip-av1.mp4`: its facts alone, since no decoder here reads AV1 |
| `04-thumb-webm-refused` | `clip.webm`: refused `media_not_image`, as the person's WebM is |
| `05-thumb-pdf-refused` | `notes.pdf`: refused `media_not_image` |
| `06-thumb-other-message-refused` | `clip.mp4` asked for with `messageId` `m4`, which doesn't send it: refused `unknown_media` |
| `clip.mp4`, `clip-av1.mp4`, `clip.webm`, `notes.pdf` | The files themselves |

Every clip shows a blue picture with a red top-left quarter. The still in `02`
is that picture drawn at the clip's stored size; Occipital decodes the same
picture from the clip, and the set uses the drawn one so its bytes are the same
whichever computer wrote it. Which codecs get a still depends on the computer
the chat lives on, as in `phone-reader-media-video-v3`.

`<name>.json` is the whole response body: `{"result": …}`, or the refusal
`{code, message}`. `<name>.request.json` is the request's `{method, params}`.
A refusal's `message` is Occipital's wording; read the `code`. The chat is a
test Broca session whose plan gives the agent prefrontal's `say`; prefrontal's
records and files are stand-ins shaped as prefrontal stores them. The test
`app_reader::broca::tests::say_video_samples` in `occipital-module` serves
every request again and fails if a reply's bytes change. `SHA256SUMS` lists
every file but this README.
