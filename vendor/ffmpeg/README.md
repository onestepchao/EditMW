# FFmpeg

`win64-lgpl-shared/` (not committed; made by `scripts\fetch-ffmpeg.ps1`) is an LGPL build of FFmpeg as
DLLs, with its headers and import libraries, from [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds).
`VERSION` says which release.

On the Mac, Editroom uses FFmpeg only to rewrap files macOS can't open; on Windows it is the whole media
layer (probing, decoding, encoding), so the app links its libraries. It links them dynamically and ships
the DLLs beside the program unchanged, which keeps to the GNU LGPL 2.1 or later: anyone can swap in
their own build of the same version. No GPL or non-free parts are used, so encoding is by the
hardware encoders (NVENC, Quick Sync, AMF) and Media Foundation rather than x264/x265.

The `ffmpeg` on PATH that `scripts\make-test-media.ps1` uses to make test clips can be any build; it is
never shipped.
