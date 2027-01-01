# The agent writes the film. Edit plays it.

[Quick start](../../README.md#quick-start) · [Workflow skill](../../.agents/skills/edit-preview/SKILL.md) · [Example source](../../films/umbra/film.rs)

The editable project lives in the host agent's workspace. The human directs the work in the host conversation and reviews the result in a browser pane. The agent chooses how to combine source footage, generated graphics, text and sound. The project can be a small script, a larger program or an existing renderer's project with a build script.

```text
Host conversation ↔ coding agent
                       │
                editable project + source media
                       │
                  renderer of choice
                  ├── review copy → .edit/previews/ → Rust → browser
                  └── delivery render → separate output file
```

## Two ways to make a film

Rust films are the default. The film CLI compiles `film.rs`, draws each scene with Cairo, mixes sound with FFmpeg and publishes the result. An agent can also use any other renderer and place a finished video in the preview folder. Both run in the host workspace. The preview server runs neither.

The engine crate supplies the frame clock and motion curves that films use. It also has an experimental clip track in [sequence.rs](../../engine/src/sequence.rs) that can generate an FFmpeg graph for straight cuts. **Films do not use that track.** To cut footage in a film, use the `Scene` and `Clip` types in [plan.rs](../../cli/src/plan.rs).

## A film is a small project

The [film guide](films.md) defines the default authoring structure. A project names its assets and orders its scenes in `film.rs`. The [compiler](../../cli/src/compile.rs) compiles imported Rust code, resolves the [timing plan](../../cli/src/plan.rs) and runs boundary checks. The [stage](../../cli/src/stage.rs) gives custom drawing functions local and global clocks. The [encoder](../../cli/src/render.rs) consumes frames and an optional mix of clip audio, soundtrack and layered tracks. This all runs in the host workspace. The server has no project execution endpoint.

## What the server knows

[The Rust server](../../server/src/main.rs) serves the compiled React app on loopback. It has no model, shell execution endpoint or knowledge of cuts, effects, keyframes or tracks. The host's normal workspace permissions govern execution. An agent with only an MCP client and no local execution or shared filesystem cannot produce a render through this server.

[The MCP handler](../../server/src/agent.rs) exposes the workflow skill and two read-only resources. It advertises no tools. A host with filesystem access can use the skill directly.

| Resource | Purpose |
|---|---|
| `skill://edit-preview/SKILL.md` | Instructions for authoring, checking and delivering work |
| `edit://preview/current` | Absolute preview directory, browser URL and latest candidate filename |

The latest candidate is a file on disk. A successful browser decode or a human review must be established separately.

## The handoff

[Preview discovery](../../server/src/preview.rs) checks the immediate children of `.edit/previews/` relative to the server working directory. A nonempty regular file is eligible if it starts with an ASCII letter or digit, contains only ASCII letters, digits, dots, underscores and hyphens, and ends in `.mp4` or `.webm`. The newest modification time wins, with filename order breaking ties. Use a fresh filename and current modification time for each version. Older versions remain accessible until removed.

Render to a hidden staging file on the same filesystem, verify it and rename it once. A failed render leaves the previous preview in place. A unique filename prevents a browser seeking within an older render from receiving bytes from a new one. The server supports byte ranges. It has no automatic cleanup or project history. Keep code versions in the host workspace.

[The monitor](../../web/src/main.tsx) polls the latest name once per second. [The player](../../web/src/Preview.tsx) waits for a decoded picture before replacing the active element. A broken new file leaves the previous player available during the session. On a page reload the browser tries the newest candidate again. Publish a corrected file with a fresh name to recover. Codec support depends on the browser.

## What we borrowed from Bloodshot

The pinned checkout offers both an editable project CLI and films written as ordinary programs. The program model fits this product particularly well.

| Source | What it does | How Edit uses the idea |
|---|---|---|
| [Copper Relay](https://github.com/anomalyco/bloodshot/blob/90a73d97b0d8b68fbaaad3f6b4293508bf2f9ea1/src/examples/flagship/copper_relay.blood) | A painter evaluates a sample time. A beat clock coordinates motion and sound. | The [Umbra example](../../films/umbra/film.rs) computes a picture from absolute seconds. It can evaluate any frame directly. |
| [Capture loop](https://github.com/anomalyco/bloodshot/blob/90a73d97b0d8b68fbaaad3f6b4293508bf2f9ea1/src/host/capture/render_loop.blood) | The host provides rendering, sampling and delivery for a scene. | The example separates the authored picture from the loop that supplies resolution, frame times and encoding. |
| [Project save](https://github.com/anomalyco/bloodshot/blob/90a73d97b0d8b68fbaaad3f6b4293508bf2f9ea1/src/project/doc/save.blood) | Stages output before publishing it. | A hidden completed file becomes visible to the player on rename. |

Umbra uses a fixed 1920 × 1080 design space. At frame number n it evaluates the scene at n / 24 seconds. The 540p and 1080p outputs both contain 144 frames over six seconds. The scene is silent. For a project with sound, derive audio timing from the same timeline and verify sync at cuts.

As an interoperability check, Bloodshot rendered frames [48, 72) from the 24 fps example into a 24-frame, one-second H.264 excerpt. The monitor uses completed media and has no Blood runtime dependency.

## Review and delivery

The agent can render a low-resolution copy of the whole composition or a short range for iteration. Identify any excerpt in chat. Use original sources and the same edit code for the full export. Check duration, stream presence, framing, text placement and audio transitions. Preserve prior outputs and keep delivery files outside the preview directory.
