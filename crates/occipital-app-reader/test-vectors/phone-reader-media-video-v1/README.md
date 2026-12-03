# phone-reader-media-video-v1

A video the person attached to a message, as an app reads it today. Occipital
decodes no video, so:

- the video's file part carries its digest (`sha256`), its size in bytes
  (`byteCount`), its `mime` and `filename`, and no picture size (`width`,
  `height`), as for any file that isn't an image;
- the thumbnail read (`session.media` with `size: "thumb"`) is refused
  `media_not_image`;
- the original's bytes read in pieces (`size: "full"`), as for any file the
  chat references: `{mime, size, offset, data}`, at most 1,048,576 bytes a
  piece, `data` in standard base64.

So an app that wants a still frame or a length today makes them itself from the
original bytes, or draws the file without them.

| Files | Case |
|---|---|
| `01-video-newest-page` | The chat's newest page: one message with text and the clip `IMG_0042.MOV` (`video/quicktime`, 1,846 bytes), as a file part and under `files` |
| `02-thumb-refused` | The clip's thumbnail read, refused `media_not_image` |
| `03-full` | The clip's original bytes, read whole in one piece |
| `IMG_0042.MOV` | The clip itself, the same bytes as in `phone-uploads-video-v1` |

`<name>.json` is the whole response body: `{"result": …}`, or the refusal
`{code, message}`. `<name>.request.json` is the request's `{method, params}`.
The chat is a test OpenCode 2 session (harness `opencode2`) on a runner that
declares the runner contract's `attachments` group and serves
`session.media_read`. Occipital's app reader served each request through the
same path a phone's route takes. The test
`app_reader::broca::tests::video_media_samples` in `occipital-module` serves
every request again and fails if a reply's bytes change. The refusal's
`message` is the test runner's wording; read the `code`. `SHA256SUMS` lists
every file but this README.
