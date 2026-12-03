# Test clips

Short clips ffmpeg wrote for the video reader's tests. Each is one second at
10 frames a second, a blue picture with a red top-left quarter, so a test can
tell from the red corner whether a frame was turned the right way.

| File | Codec | Stored | Turned | Notes |
|---|---|---|---|---|
| `h264.mp4` | H.264 High | 64×64 | no | Movie header first (`+faststart`) |
| `h264-moov-at-end.mp4` | H.264 High | 64×64 | no | Movie header after the media data |
| `h264-portrait.mp4` | H.264 High | 64×32 | a quarter clockwise | The matrix an iPhone writes for a portrait video |
| `h264-rotated-ccw.mp4` | H.264 High | 64×32 | a quarter counter-clockwise | |
| `h264-upside-down.mp4` | H.264 High | 64×32 | half | |
| `hevc.mov` | HEVC (`hvc1`) | 64×64 | no | QuickTime |
| `hevc-portrait.mov` | HEVC (`hvc1`) | 64×32 | a quarter clockwise | QuickTime, as an iPhone records a portrait video |
| `av1.mp4` | AV1 | 64×64 | no | |
| `vp9.mp4` | VP9 | 64×64 | no | |
| `vp9.webm` | VP9 | 64×64 | no | WebM, which the reader doesn't read |

The H.264 clips allow two B-frames, so a decoder may hold its first picture
back until it is flushed. How each turned clip should look was checked
against ffmpeg's own upright render of it.

To write them again (the picture, then the turned copies of a 64×32 one):

```sh
SRC='color=c=blue:s=64x64:d=1:r=10[bg];color=c=red:s=32x32:d=1:r=10[fg];[bg][fg]overlay=0:0,format=yuv420p'
ffmpeg -filter_complex "$SRC" -c:v libx264 -profile:v high -g 10 -bf 2 -movflags +faststart h264.mp4
ffmpeg -filter_complex "$SRC" -c:v libx264 -profile:v high -g 10 -bf 2 h264-moov-at-end.mp4
ffmpeg -filter_complex "$SRC" -c:v libx265 -tag:v hvc1 -g 10 hevc.mov
ffmpeg -filter_complex "$SRC" -c:v libsvtav1 av1.mp4
ffmpeg -filter_complex "$SRC" -c:v libvpx-vp9 vp9.mp4
ffmpeg -filter_complex "$SRC" -c:v libvpx-vp9 vp9.webm
# With a 64x32 picture and a 32x16 red quarter, written to wide.mp4 and wide.mov:
ffmpeg -display_rotation -90 -i wide.mp4 -c copy -movflags +faststart h264-portrait.mp4
ffmpeg -display_rotation 90 -i wide.mp4 -c copy -movflags +faststart h264-rotated-ccw.mp4
ffmpeg -display_rotation 180 -i wide.mp4 -c copy -movflags +faststart h264-upside-down.mp4
ffmpeg -display_rotation -90 -i wide.mov -c copy -tag:v hvc1 hevc-portrait.mov
```
