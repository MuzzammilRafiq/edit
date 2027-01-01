# Edit engine

Small optional building blocks for programs written by the host agent. The Rust crate uses only the standard library. The server is a separate crate and can serve a preview produced by any renderer.

## Source map

Parts of this engine are adapted from the pinned [Bloodshot source](https://github.com/anomalyco/bloodshot/tree/90a73d97b0d8b68fbaaad3f6b4293508bf2f9ea1), copyright 2026 Anomaly. Keep [the upstream MIT notice](LICENSE-BLOODSHOT) with distributions that include the port. The reference checkout and Blood toolchain are unnecessary for builds or renders.

| Local code | Upstream reference | Adaptation |
|---|---|---|
| [clock.rs](src/clock.rs) | [Composition rate](../references/editors/bloodshot/src/stage/comp/rate.blood), [time](../references/editors/bloodshot/src/core/time.blood), [chunk partitioning](../references/editors/bloodshot/src/host/commands/cli_parse.blood) | Rust u128 intermediates, exact fractional rates, direct frame-to-sample calculation, nonempty chunks on a selectable picture group size |
| [motion.rs](src/motion.rs) | [Time envelopes](../references/editors/bloodshot/src/core/time_envelopes.blood), [ease curves](../references/editors/bloodshot/src/core/ease.blood) | Clamped ramps, quintic easing, flashes and cubic Bézier values in double precision. No derivative or spring API |
| [sequence.rs](src/sequence.rs) | [Clip and sequence model](../references/editors/bloodshot/src/edit/sequence.blood), [splice](../references/editors/bloodshot/src/edit/ops.blood) | Immutable single tracks with half-open source windows, fractional and reverse lookup, interval replacement and gap handling. A shared track can drive linked picture and sound |
| [ffmpeg.rs](src/ffmpeg.rs) | Local implementation | Generate one FFmpeg filter graph from continuous forward clips at 1× speed with compatible video and audio streams |
| [wasm.rs](src/wasm.rs), [compile.ts](compile.ts), [footage.ts](footage.ts), [build-state.ts](build-state.ts) and [render.ts](render.ts) | Local implementation | Run the Rust clock, interval validation and easing math from Node. TypeScript samples scenes and footage clips on a browser canvas, builds sample-accurate 48 kHz audio mixes, fingerprints inputs, guards against stale previews, writes build reports and encodes via FFmpeg |

The native Rust API provides all modules above except the WebAssembly adapter. The JavaScript adapter exposes only the timing and curve subset. Zero duration gives zero frames here. All ranges are half-open and a clip ending between output frames is rejected. Fractional and reverse mappings are available for authoring and lookup. The simple FFmpeg graph rejects unsupported speeds and gaps. It assumes constant frame rate, aligned picture and sound starting at zero and already matched input formats.

## Run

Use `sh scripts/cargo.sh test -p edit-engine` from the workspace root. The media test requires FFmpeg. For the TypeScript example, install Node 24+, Chrome, FFmpeg with libx264, ffprobe and the Rust target `rustup target add wasm32-unknown-unknown`. Source `$HOME/.cargo/env` first if rustup is outside PATH. Run `npm ci` once.

- `npm run example` publishes the six-second preview.
- `npm run example -- --range=48:72` publishes just the one-second excerpt at 24 fps.
- `npm run example:final` renders the full composition in 1080p to a separate delivery directory.

The [example](../films/umbra/film.ts) uses two scenes and shared drawing functions. See the [project guide](../films/README.md) for the folder layout, asset types and scene API. For a different drawing method, use the native library directly or supply an independent renderer. See [editor internals](../docs/editor-internals.md) for a recorded-media example.
