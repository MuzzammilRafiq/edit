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

The [edit-preview skill](.agents/skills/edit-preview/SKILL.md) lives in the repository. The server also exposes it through MCP skills and as a readable resource at `skill://edit-preview/SKILL.md`. A second read-only resource, `edit://preview/current`, gives the server’s preview folder, URL and most recent filename. Edit advertises zero MCP tools.

## A project for each film

The [film guide](library/guides/films.md) covers authoring, assets, timing and compilation. In a new project the agent edits `films/<name>/film.rs`, `scenes/`, `shared/` and `assets/`. Each scene declares its duration once. The Rust CLI calculates the timeline, checks the media, draws scene boundaries and writes an inspectable plan. The browser remains playback-only.

## Try the example

Install the [native dependencies](library/guides/engine.md#run), then run `npm run example` in another terminal. [Umbra](films/umbra/film.rs) draws a silent six-second eclipse at 24 fps. The monitor picks up the new 960 × 540 render automatically. Press Space or click the picture to play or pause, and scrub to review a moment. Run `npm run example -- --range=48:72` for a one-second excerpt. Try asking your coding agent to delay the title reveal by half a second and publish another preview.

`npm run example:final` uses the same scene and clock for a separate 1920 × 1080 MP4 in `output/films/umbra/`. These commands belong to the example. Any project code can publish a playable render.

## Publish from any renderer

1. Keep the original footage and editable project in the host workspace. Render a review copy using the language and libraries that best fit the job.
2. Check duration, decoding, picture and audio before publication. Rename a finished file into `.edit/previews/` under the server's working directory. Use a new filename like `review-003.mp4` each time. The [architecture](library/docs/architecture.md) describes accepted names and the handoff.
3. The player checks for new versions once a second. It keeps the previous picture until the next file starts decoding. A fresh version opens paused at the prior playback position when possible. Export from the project and original sources to a separate directory.

**Local access.** The server binds to loopback. Local clients can discover the preview directory and retrieve published previews, including older files by name. Keep private source media out of that folder. The playback server never executes film code. The CLI compiles and runs trusted Rust with your local permissions. The host controls its own execution and data access.

## Development

Use `npm run dev` for Vite at [127.0.0.1:5173](http://127.0.0.1:5173/) with the same Rust server on 4317. Restart after Rust or embedded skill changes. Use `npm run build` for type checking and compilation. Use `npm test` for Rust, compiler, browser and MCP tests with the [engine prerequisites](library/guides/engine.md#run) installed.

## Workspace

| Folder | Responsibility |
|---|---|
| [cli](cli/src/lib.rs) | Rust film commands, import, timeline planning, media validation, audio mixing instructions, rendering, verification and publication |
| [engine](engine/src/lib.rs) | Rust clock, curves, track operations, filter graphs |
| [server](server/src/main.rs) | Loopback playback server and read-only MCP resources |
| [web](web/src/) | React playback monitor |
| [films](films/) | Editable Rust compositions and source assets |
| [library](library/README.md) | Guides, local research and reference projects |

Cargo artifacts go to `build/cargo/`, the static monitor to `build/web/` and Playwright results to `build/test-results/`. Film reports and stills stay in `.edit/build/`. Published previews stay in `.edit/previews/` and full-resolution deliveries in `output/films/`.

The Rust CLI compiles each film into a local executable. Cairo draws the frames and FFmpeg handles decoding, mixing and encoding. Node and Chrome are only needed for web development and testing. Use `sh scripts/film.sh check umbra` to run the film CLI without npm.
