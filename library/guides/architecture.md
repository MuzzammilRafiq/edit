# Architecture

## One folder per film

[The CLI](../../cli/src/main.rs) embeds the [template](../../template/AGENTS.md), authoring guide and compiled browser UI. [Initialization](../../cli/src/init.rs) creates a Cargo project with its own agent instructions, skill, source, assets and build configuration. The playground uses the same command. The agent works directly with local files and processes.

[The compiler](../../cli/src/compile.rs) asks Cargo for the project binary and diagnostics. Cargo shares intermediate artifacts across films. Edit copies the executable into a private run directory and passes a job file to [edit-film](../../film/src/lib.rs). The library resolves the [plan](../../film/src/plan.rs), checks assets and scene boundaries, draws with [Cairo](../../film/src/stage.rs) and [encodes and verifies](../../film/src/render.rs) with FFmpeg. The engine supplies frame timing and motion curves. Its experimental sequence model is separate.

[Build state](../../film/src/state.rs) lives in the project's `.edit/` directory. Sequence numbers prevent late renders from replacing newer drafts. Fingerprints cover the plan, Cargo dependency paths, manifest, lockfile and declared assets. Keep other inputs deterministic.

[The loopback server](../../server/src/lib.rs) serves the embedded player and published media. It never executes film code. Other renderers use the same folder handoff.

## The handoff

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
