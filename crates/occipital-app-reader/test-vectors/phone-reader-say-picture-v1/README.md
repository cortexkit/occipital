# phone-reader-say-picture-v1

The small picture of a picture an agent sends with `say`. Before this set an app
had to load the whole file from prefrontal to draw it in a chat.

Prefrontal's message record names a sent picture in the `message` part's
`media`:

```json
{"kind": "image", "artifact": "art_00000000000000b1", "mime": "image/png",
 "byteCount": 32899, "width": 2048, "height": 1024}
```

Its thumbnail is `session.media` with `size: "thumb"`, naming the `artifact` and
the `messageId` of the message that sends it in place of `sha256`, as for a sent
video's still (`phone-reader-say-video-v1`):

```json
{"session": "alfonso:head", "artifact": "art_00000000000000b1",
 "messageId": "m2", "size": "thumb"}
```

It answers as the thumbnail read on the person's own picture does,
`{mime, width, height, data}`: at most 1024 pixels on the longest side, upright,
a JPEG, or a PNG when the picture has transparent pixels. `size: "full"` isn't
served for an artifact; the app reads the file's bytes from prefrontal.

An older Occipital refuses the read `media_not_image` for every sent picture. So
an app may always ask for the small one first, and take the whole file from
prefrontal when it is refused.

| Refusal | Meaning | What the app does |
|---|---|---|
| `media_not_image` | not a picture Occipital decodes (PNG, JPEG, WebP and GIF are) | final; take the whole file |
| `media_too_large_to_thumb` | over 32 MiB or 50 million pixels | final; take the whole file, or show its name |
| `unknown_media` | the named message sends no such file | final |
| `provider_unavailable` | the file couldn't be read now | ask again later |

| Files | Case |
|---|---|
| `01-newest-page` | The chat's newest page: the person's message, then two `say` messages. `m2` sends `wide.png` and `glass.png`, `m4` sends `drawing.svg` |
| `02-thumb-large` | `wide.png`, 2048 by 1024 pixels: a JPEG of 1024 by 512 |
| `03-thumb-see-through` | `glass.png`, half transparent: a PNG in its own size, 120 by 80 |
| `04-thumb-svg-refused` | `drawing.svg`: refused `media_not_image` |
| `05-thumb-other-message-refused` | `wide.png` asked for with `messageId` `m4`, which doesn't send it: refused `unknown_media`, although its small picture is already made |
| `wide.png`, `glass.png`, `drawing.svg` | The files themselves |

`<name>.json` is the whole response body: `{"result": …}`, or the refusal
`{code, message}`. `<name>.request.json` is the request's `{method, params}`.
A refusal's `message` is Occipital's wording; read the `code`. The chat is a
test Broca session whose plan gives the agent prefrontal's `say`; prefrontal's
records and files are stand-ins shaped as prefrontal stores them. The test
`app_reader::broca::tests::say_picture_samples` in `occipital-module` serves
every request again and fails if a reply's bytes change. `SHA256SUMS` lists
every file but this README.
