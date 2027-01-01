# Edit · A playback monitor for video made in code

Describe the edit in your coding agent. The agent writes the project, chooses the rendering approach, checks the result and publishes a lightweight preview. Watch it in the sidebar and give feedback in the same conversation. Ask the agent for the final export when you are ready.

The viewer has playback and scrubbing only. There is no editing tool catalog, required project language, in-app chat or export panel.

## Run the prototype

With a recent Node.js LTS, npm and stable Rust on macOS or Linux, run these commands in the repository root.

```sh
npm ci
npm start
```

`npm ci` is for first setup or a changed lockfile. `npm start` builds the web assets and runs one local Rust server. Open [Edit](http://127.0.0.1:4317/) in the host’s browser pane or an adjacent browser window. The host needs permission to run code and write files in the same workspace. MCP is optional. Each host controls its own window layout and permissions.

| Host | Setup |
|---|---|
| [Codex](https://developers.openai.com/codex/mcp/) | Open this trusted project in a fresh thread after starting the server. [Project settings](.codex/config.toml) register `edit`. Check with `codex mcp get edit`. |
| [Claude Code](https://code.claude.com/docs/en/mcp) | Start Claude Code in this repository and approve the [project server](.mcp.json) when prompted. Check with `claude mcp get edit`. |
| Other local MCP clients | Add a Streamable HTTP server named `edit` at `http://127.0.0.1:4317/mcp`. The client needs to be able to reach this machine’s loopback interface. |

The [edit-preview skill](.agents/skills/edit-preview/SKILL.md) lives in the repository with a link under [Claude’s skills directory](.claude/skills/edit-preview/SKILL.md). The server also exposes it through MCP skills and as a readable resource at `skill://edit-preview/SKILL.md`. A second read-only resource, `edit://preview/current`, gives the server’s preview folder, URL and most recent filename. Edit advertises zero MCP tools.

## A project for each film

The [film guide](films/README.md) covers authoring, assets, timing and compilation. In a new project the agent edits `films/<name>/film.ts`, `scenes/`, `shared/` and `assets/`. Each scene declares its duration once. The compiler calculates the timeline, checks the media, draws scene boundaries and writes an inspectable plan. The browser remains playback-only.

## Try the example

The optional [local engine](engine/README.md) compiles its Rust clock and curves to WebAssembly. Install the target once with `rustup target add wasm32-unknown-unknown`. With Node 24+, Chrome, FFmpeg with libx264 and ffprobe installed, run `npm run example` in another terminal. [Umbra](films/umbra/film.ts) draws a silent six-second eclipse at 24 fps. The monitor picks up the new 960 × 540 render automatically. Press Space or click the picture to play or pause, and scrub to review a moment. Run `npm run example -- --range=48:72` for a one-second excerpt. Try asking your coding agent to delay the title reveal by half a second and publish another preview.

`npm run example:final` uses the same scene and clock for a separate 1920 × 1080 MP4 in `output/films/umbra/`. These commands belong to the example. Any project code can publish a playable render.

## Publish from any renderer

1. Keep the original footage and editable project in the host workspace. Render a review copy using the language and libraries that best fit the job.
2. Check duration, decoding, picture and audio before publication. Rename a finished file into `.edit/previews/` under the server's working directory. Use a new filename like `review-003.mp4` each time. The [architecture](docs/architecture.md) describes accepted names and the handoff.
3. The player checks for new versions once a second. It keeps the previous picture until the next file starts decoding. A fresh version opens paused at the prior playback position when possible. Export from the project and original sources to a separate directory.

**Local access.** The server binds to loopback. Local clients can discover the preview directory and retrieve published previews, including older files by name. Keep private source media out of that folder. Edit does not run generated code or send frames to a model. The host controls its own execution and data access.

## Development

Use `npm run dev` for Vite at [127.0.0.1:5173](http://127.0.0.1:5173/) with the same Rust server on 4317. Restart after Rust or embedded skill changes. Use `npm run build` for type checking and compilation. Use `npm test` for Rust, compiler, browser and MCP tests with the [engine prerequisites](engine/README.md#run) installed.

## Inside the editor

[Follow a half-second cut through the source code](docs/editor-internals.md). See how Shotcut, FreeCut, Remotion and LosslessCut organize media, timing, rendering and export. Our [Rust track](engine/src/sequence.rs) and [media test](engine/tests/av.rs) implement the example without a Bloodshot runtime.

## Research and design

**Start with [How Bloodshot works](docs/projects/bloodshot/README.md).** Then read [MakeMyClip](docs/projects/makemyclip/README.md) for the conversational editing workflow and [FreeCut](docs/projects/freecut/README.md) for the mechanics of pointing at a video.

## What we know so far

On this Mac, Bloodshot took a three-second test video, removed half a second and produced 75 frames at 30 fps. The first frame after the cut matched the intended source picture pixel for pixel. A test sound moved by the same half second. Undo worked and an attempt to undo the wrong version was rejected.

**Live preview failed in that test.** A short render with audio worked. The first prototype can play these short files while we investigate live preview. We still need to compare engines on real speech, captions and moving objects. [Read the experiment and its limits](docs/bloodshot-lab.md).

## Explore all 13 projects

Each link opens a short README with a concrete example, an idea to borrow and a limitation. Each README links to the full source walkthrough.

| What you want to understand | Read these projects |
|---|---|
| How an AI can change a video safely | [Bloodshot](docs/projects/bloodshot/README.md) · [MakeMyClip](docs/projects/makemyclip/README.md) |
| How to choose cuts and keep speech natural | [Auto-Editor](docs/projects/auto-editor/README.md) · [Video Editing Skill](docs/projects/video-editing-skill/README.md) · [Agent Video Editor](docs/projects/agent-video-editor/README.md) |
| How to select highlights and frame a speaker | [AutoClip](docs/projects/autoclip/README.md) |
| How to point, preview and undo | [FreeCut](docs/projects/freecut/README.md) · [Shotcut](docs/projects/shotcut/README.md) · [LosslessCut](docs/projects/lossless-cut/README.md) |
| How to animate titles and captions | [HyperFrames](docs/projects/hyperframes/README.md) · [Remotion](docs/projects/remotion/README.md) · [Remotion Skills](docs/projects/remotion-skills/README.md) |
| How to evaluate an editor under development | [OpenCut](docs/projects/opencut/README.md) |

## Go deeper

- [Architecture](docs/architecture.md) explains the proposed product, selection math, model tools, history and build sequence.
- [Reuse plan](docs/reuse.md) compares what we could adopt, what to study and what to defer.
- [Engineering index](docs/README.md) opens the detailed source studies, Blood language notes and experiments.
- [Reference library](references/README.md) lists the original repositories and explains how to restore the pinned local copies.
