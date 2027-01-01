# Edit engine

The engine crate is small and uses only the standard library. Films use its frame clock and motion curves. Drawing, sound and encoding live in the film library. The server is a separate crate and can serve a preview produced by any renderer.

**The clip track is experimental.** `sequence.rs` and `ffmpeg.rs` are tested, but the film library does not use them yet. Their `Clip` and `Track` are different from the types used in films, which live in [plan.rs](../../film/src/plan.rs).

## Source map

Parts of this engine are adapted from the pinned [Bloodshot source](https://github.com/anomalyco/bloodshot/tree/90a73d97b0d8b68fbaaad3f6b4293508bf2f9ea1), copyright 2026 Anomaly. Keep [the upstream MIT notice](../../engine/LICENSE-BLOODSHOT) with distributions that include the port. The reference checkout and Blood toolchain are unnecessary for builds or renders.

| Local code | Upstream reference | Adaptation |
|---|---|---|
| [clock.rs](../../engine/src/clock.rs) | [Composition rate](https://github.com/anomalyco/bloodshot/blob/90a73d97b0d8b68fbaaad3f6b4293508bf2f9ea1/src/stage/comp/rate.blood), [time](https://github.com/anomalyco/bloodshot/blob/90a73d97b0d8b68fbaaad3f6b4293508bf2f9ea1/src/core/time.blood), [chunk partitioning](https://github.com/anomalyco/bloodshot/blob/90a73d97b0d8b68fbaaad3f6b4293508bf2f9ea1/src/host/commands/cli_parse.blood) | Rust u128 intermediates, exact fractional rates, direct frame-to-sample calculation, nonempty chunks on a selectable picture group size |
| [motion.rs](../../engine/src/motion.rs) | [Time envelopes](https://github.com/anomalyco/bloodshot/blob/90a73d97b0d8b68fbaaad3f6b4293508bf2f9ea1/src/core/time_envelopes.blood), [ease curves](https://github.com/anomalyco/bloodshot/blob/90a73d97b0d8b68fbaaad3f6b4293508bf2f9ea1/src/core/ease.blood) | Clamped ramps, quintic easing, flashes and cubic Bézier values in double precision. No derivative or spring API |
| [sequence.rs](../../engine/src/sequence.rs) (experimental) | [Clip and sequence model](https://github.com/anomalyco/bloodshot/blob/90a73d97b0d8b68fbaaad3f6b4293508bf2f9ea1/src/edit/sequence.blood), [splice](https://github.com/anomalyco/bloodshot/blob/90a73d97b0d8b68fbaaad3f6b4293508bf2f9ea1/src/edit/ops.blood) | Immutable single tracks with half-open source windows, fractional and reverse lookup, interval replacement and gap handling. A shared track can drive linked picture and sound |
| [ffmpeg.rs](../../engine/src/ffmpeg.rs) (experimental) | Local implementation | Generate one FFmpeg filter graph from continuous forward clips at 1× speed with compatible video and audio streams |
| [Compiler](../../cli/src/compile.rs) | Local implementation | Compile trusted Rust compositions and discover imported sources |
| [Stage](../../film/src/stage.rs) | Local implementation | Draw on Cairo surfaces with FreeType fonts, SVG images and FFmpeg footage |
| [Rendering](../../film/src/render.rs) | Local implementation | Stream raw BGRA pixels to FFmpeg and verify the output before publication |

## Run

Use current stable Rust (Cargo 1.91+ for the shared build cache), pkg-config, Cairo, FreeType with WOFF2 support, FFmpeg with libx264 and AAC, and ffprobe. On macOS with Homebrew run `brew install pkg-config cairo freetype ffmpeg`. On Linux install the corresponding development packages and FFmpeg.

After building, run `../../build/cargo/debug/edit check` from `examples/umbra/`. The CLI executes local Rust code with your permissions. Only build trusted films.

Use `npm ci` and `npm run playground` to build Edit and create a film. The full test suite uses Node 24+ and Chrome for the monitor tests. Run `npm test` to exercise the native engine, film library and monitor.

## Example assets

Totality uses an excerpt of a NASA eclipse recording. Its [source note](../../examples/totality/assets/footage/SOURCE.md) gives the credit, terms and conversion command.

Both example films include EB Garamond Regular from the [pinned HyperFrames font collection](https://github.com/heygen-com/hyperframes/tree/e3234d152f73953a1b285dc2ac931201b53ca0e0/skills/hyperframes/assets/frame-presets/code-editorial/fonts). Its [SIL Open Font License](../../examples/umbra/assets/fonts/OFL-eb-garamond.txt) travels with the font.
