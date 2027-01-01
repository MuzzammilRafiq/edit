# Architecture

## One folder per film

[The CLI](../../cli/src/main.rs) embeds the [template](../../template/AGENTS.md), authoring guide and compiled browser UI. [Initialization](../../cli/src/init.rs) creates a Cargo project with its own agent instructions, skill, source, assets and build configuration. The playground uses the same command. The agent works directly with local files and processes.

[The compiler](../../cli/src/compile.rs) asks Cargo for the project binary and diagnostics. Cargo shares intermediate artifacts across films. Edit copies the executable into a private run directory and passes a job file to [edit-film](../../film/src/lib.rs). The library resolves the [plan](../../film/src/plan.rs), checks assets and scene boundaries, draws with [Cairo](../../film/src/stage.rs) and [encodes and verifies](../../film/src/render.rs) with FFmpeg. The engine supplies frame timing and motion curves. Its experimental sequence model is separate.

[Build state](../../film/src/state.rs) lives in the project's `.edit/` directory. Sequence numbers prevent late renders from replacing newer drafts. Fingerprints cover the plan, Cargo dependency paths, manifest, lockfile and declared assets. Keep other inputs deterministic.

## Overlapping pictures

The film compiler splits the base sequence at cuts and layer boundaries. Each interval stores its base scene and the active layer indices in drawing order. The renderer looks up the interval by frame number, so a seek, an excerpt and a full render use the same local times. Layer audio uses the same source offset, speed and fades as base footage and mixes separately from the concatenated cuts.

[Layer rendering](../../film/src/stage/layers.rs) fits the source into the layer rectangle at the requested resolution. Each active insert has its own decoder and reusable surface, including when two inserts sample different parts of one file. Continuing inserts decode alongside the base, with at most three parallel inserts and one scaled buffer per native decoder. The renderer composites them in declaration order. Opaque full-frame inserts can hide lower pictures. A drawing gets a fresh Cairo context on the same canvas. A translucent layer with a drawing uses a temporary group to apply opacity once. Plain cuts retain the direct video path. Verified renders always read originals.

## Live playback

`edit play` runs trusted project code. The [CLI watcher](../../cli/src/live.rs) checks source, Cargo configuration and asset metadata, debounces saves, and compiles a private film process. The previous process remains available during compilation. Only a successful startup replaces it. Each revision owns its caches. The monitor keeps the last displayed frame and requests its position in the new film. Changes to dependencies outside the project may require restarting the command.

The [film process](../../film/src/live.rs) loads the plan and assets once. It reads requests on a private Unix socket and paints only a requested frame and up to 32 nearby frames while idle. A 96 MiB cache holds at most 120 pictures. The monitor renders at half size with a 960-pixel long-edge cap, reducing resolution again if playback falls behind. For simple clips the monitor fits the decoded pixels over black using WebGL 2 or Canvas 2D. Frames with drawing callbacks or active layers use Cairo for composition.

Visible clips use in-process libav decoding with an FFmpeg command-line fallback. Large opaque sources, including layer clips, get seekable intraframe proxies in `.edit/proxies/` in the background. The cache key includes source path, size, modification time, dimensions and frame rate. Custom `Frame::video` calls retain original pixel dimensions. Proxies are disposable. Stop playback before clearing them. Verified renders always read original footage.

[Monitor details](../../film/src/monitor.rs) travel with each live revision. For published previews, Edit stores the same details in `.edit/latest-preview.json`. The file player only receives them when the output filename matches. Scene offsets, visible layers and audio intervals are clipped to the selected range and measured in preview frames. The [timeline](../../web/src/Timeline.tsx) restores the original frame numbers when copying a reference. Images and fonts are listed as registered because drawing callbacks choose them at runtime.

The [loopback WebSocket](../../server/src/live.rs) accepts only same-origin monitor requests with a revision, kind (0 for normal, 1 for reduced, 2 for audio, 3 for layer coverage) and frame number. The [monitor](../../web/src/playback.ts) pipelines requests during playback and discards replies from before the latest seek. Picture packets contain three little-endian 32-bit integers (width, height, fit) and BGRA pixels. Audio packets carry stereo float samples at 48 kHz from a continuous FFmpeg mix. Web Audio schedules them on its clock. Silent films use a monotonic clock. Live playback skips full-file hashing and boundary checks and never updates review state.

Once a paused frame settles, the player requests coverage for its active layers. The renderer draws each layer on transparent pixels and sends runs of occupied four-pixel cells with the layer bounds. The [picker](../../web/src/ReferencePicker.tsx) checks the top layer first. Translucent washes covering the whole frame remain selectable in the timeline. File previews use placement metadata and have no coverage masks.

## File playback and other renderers

`edit play --files` serves completed media without running the film. It can run alongside a live monitor on a different port.

[Preview discovery](../../server/src/preview.rs) checks the immediate children of `previews/` in the project root. A nonempty regular file is eligible if it starts with an ASCII letter or digit, contains only ASCII letters, digits, dots, underscores and hyphens, and ends in `.mp4` or `.webm`. The newest modification time wins, with filename order breaking ties. Use a fresh filename and current modification time for each version. Older versions remain accessible until removed.

Render to a hidden staging file on the same filesystem, verify it and rename it once. A failed render leaves the previous preview in place. A unique filename prevents a browser seeking within an older render from receiving bytes from a new one. The server supports byte ranges. It has no automatic cleanup or project history. Keep code versions in the host workspace.

[The monitor](../../web/src/main.tsx) polls the latest name once per second. [The player](../../web/src/Preview.tsx) waits for a decoded picture before replacing the active element. A broken new file leaves the previous player available during the session. On a page reload the browser tries the newest candidate again. Publish a corrected file with a fresh name to recover. Codec support depends on the browser.

## What we borrowed from Bloodshot

The pinned checkout offers both an editable project CLI and films written as ordinary programs. The program model fits this product particularly well.

| Source | What it does | How Edit uses the idea |
|---|---|---|
| [Copper Relay](https://github.com/anomalyco/bloodshot/blob/90a73d97b0d8b68fbaaad3f6b4293508bf2f9ea1/src/examples/flagship/copper_relay.blood) | A painter evaluates a sample time. A beat clock coordinates motion and sound. | The [Umbra example](../../examples/umbra/src/main.rs) computes a picture from absolute seconds. It can evaluate any frame directly. |
| [Capture loop](https://github.com/anomalyco/bloodshot/blob/90a73d97b0d8b68fbaaad3f6b4293508bf2f9ea1/src/host/capture/render_loop.blood) | The host provides rendering, sampling and delivery for a scene. | The example separates the authored picture from the loop that supplies resolution, frame times and encoding. |
| [Project save](https://github.com/anomalyco/bloodshot/blob/90a73d97b0d8b68fbaaad3f6b4293508bf2f9ea1/src/project/doc/save.blood) | Stages output before publishing it. | A hidden completed file becomes visible to the player on rename. |

Umbra uses a fixed 1920 × 1080 design space. At frame number n it evaluates the scene at n / 24 seconds. The 540p and 1080p outputs both contain 144 frames over six seconds. The scene is silent. For a project with sound, derive audio timing from the same timeline and verify sync at cuts.

As an interoperability check, Bloodshot rendered frames [48, 72) from the 24 fps example into a 24-frame, one-second H.264 excerpt. The monitor uses completed media and has no Blood runtime dependency.

## Review and delivery

The agent can render a low-resolution copy of the whole composition or a short range for iteration. Identify any excerpt in chat. Use original sources and the same edit code for the full export. Check duration, stream presence, framing, text placement and audio transitions. Preserve prior outputs and keep delivery files outside the preview directory.
