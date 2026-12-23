Extracted from kid-engine. GIM RGBA8888/index8, PSMF AVC and first ATRAC track, unencrypted ADX type 3 and mono AHX packet reconstruction. Decoding MPEG packets and playing streams remain caller responsibilities. Review attribution and licensing before distribution.

Format references include Sebastian Hagen's e17p (https://github.com/uyjulian/e17p), the Infinity PSP translation tooling (https://github.com/DreamTrad/Infinity-PSP-TL), the MultimediaWiki ADX description and FFmpeg's ADX coefficient documentation and implementation. The reference projects are not bundled. No original game program, assets, scripts, fonts, save files or firmware are distributed here.

This document describes the development tree. A complete dependency attribution review is pending before distribution.

## Playback and compositing

`playback::Playback<A, I>` runs a decoder on a bounded channel. Send an optional timeline, a single aligned audio clip and timestamped pictures in order. Poll from the presentation thread and return the audio duration from the submission callback. Pause the audio device separately. Drop disconnects the channel before joining. A decoder doing work outside the channel must check the cancellation flag. Do not retain a cloned sender after decoding.

`composite::Raster` borrows straight RGBA8 data. Region blits use integer pixels. Viewport displacement and sprite destination bounds use sixteenths of a pixel. Sprite source bounds use texels. The compositor keeps destination alpha untouched. Engine-specific color keys, palette rules and blend modes remain with the caller.

## Bitmap glyphs and transitions

`glyph::PairBitmap` reads a two-bit coverage index from either half of a four-bit texel, using an explicit row pitch and four coverage levels. Nearest sampling accepts output dimensions. Linear sampling takes a scale where 4096 means 1×. Both produce eight-bit masks. Select the glyph index and apply bearings and tracking in the engine.

`transition` provides threshold tables, staggered bands, nearest mask overlays, solid fades and column gradients. Column blends use 0–128 weights. RGB interpolation uses 0–256 weights. Solid overlays use 0–255 alpha. All preserve destination alpha except explicit `replace_alpha`.

## Decoder data formats

`tim2::decode` reads the first indexed 8-bit picture with a 256-entry RGBA32 palette. Its output uses the same straight RGBA surface as GIM. Bundle directories stay with the caller.

`avi::timeline` reads the first video and audio stream headers and OpenDML frame count. It reports the longer stream duration and computes frame timestamps from the stream ratio. It does not decode media.

`frames::pcm16` converts mono or stereo little-endian signed 16-bit samples to stereo floats. A signed frame offset controls silence or trimming. `frames::bgrx` converts padded BGRX to opaque RGBA, including bottom-up rows with negative stride.

## Shared raster and playback operations

- `raster_ops::blit` clips both source and destination. The source rectangle is [left, top, right, bottom), and the destination is the placement of the original source rectangle. Copy overwrites all channels. Alpha uses straight source-over. Color and ConstantOpacity preserve destination alpha and use different fixed-point weights.
- `coverage_red` samples the upper-left coordinate of each destination pixel. Supply a pixel budget. `multiply_alpha` applies a 256-entry lookup table and multiplies existing alpha with nearest rounding. This differs from replacing the alpha plane and from center-sampled color overlays.
- `tint` and `filter_rows` implement explicit color transfer and clipped edge normalization. Consumers retain opcode mapping and cache keys. `spline` supplies uniform natural-cubic coefficients only. Motion timing, repeat and anchors belong to the caller.
- `timing::align_pts` takes a sample rate and a jitter tolerance in frames. Reset the expected sample on seek. `PlayedSpans` maps submitted positions to device playback, leaving silence between spans unmapped. Clear spans on reset. `hold_due` keeps the latest eligible frame and all future frames, including when video indices repeat.
- `frames::rgba_from_bgra` preserves alpha. `swap_red_blue` also supports an explicit opaque alpha override. Use only on complete RGBA-sized pixels.

The integration references are the ShinkiEMU native ADV32, CMVS, Lucifen and Musica producers. Keep their GPL-3.0-only provenance and the earlier kid-engine attribution in review. This unpublished package must not be treated as cleared for redistribution by the enclosing workspace license alone.
