# Edit · Make videos by directing a coding agent

Video editing is programming. In Edit, each film is a small Rust program. You describe the edit to your coding agent, and the agent writes the code. Edit compiles the film, draws the frames, mixes the sound, checks the result and shows a preview in a simple browser player. You watch it, reply in the same chat and ask for the final export when you are happy.

1. **Direct.** Tell your agent what you want, with or without footage.
2. **Write.** The agent edits `films/<name>/film.rs`. Scenes play in order, and each one sets its length in frames and has a clip, a drawing function or both.
3. **Preview.** The film command renders a half-size copy and verifies it. The player picks it up automatically.
4. **Deliver.** The agent exports at full resolution from the same code and the original media.

## What Edit is and is not

- **The code is the edit.** There is no separate project file or timeline to keep in sync. The same inputs should always give the same frames.
- **Original media stays untouched.** Importing copies footage into the film's `assets/` folder. Cuts only choose which frames to read.
- **The agent makes the creative decisions with you.** Edit has no built-in AI, chat, effect catalog or MCP editing tools.
- **The player only plays.** It can play, pause, scrub and load new previews. It has no editing or export controls.
- **Rust films are the default, not a requirement.** An agent can use any renderer and publish the result to the same player.

Edit is in early alpha. Commands and film code may change without backward compatibility.

## Quick start

You need macOS or Linux, stable Rust, a recent Node.js LTS with npm, and the [native libraries](library/guides/engine.md#run) for rendering films. Run these commands from the repository root.

```sh
npm ci
npm start
```

Open [the player](http://127.0.0.1:4317/) in your agent's browser pane or a normal browser window. Then publish the example from a second terminal:

```sh
npm run example
```

[Umbra](films/umbra/film.rs) is a silent six-second eclipse drawn entirely in code. Press Space or click the picture to play. Then ask your agent to delay the title by half a second and publish another preview.

[Totality](films/totality/film.rs) shows how to edit real footage. It cuts one NASA eclipse recording into three scenes, speeds one up and adds a title. Publish it with `npm run film -- preview totality`.

To edit your own video, start a film from it:

```sh
npm run film -- new my-film path/to/take.mp4
npm run film -- preview my-film
```

## Film commands

| Command | Result |
|---|---|
| `npm run film -- probe FILE` | Show a media file's size, frame rate, duration and audio |
| `npm run film -- new NAME [SOURCE...]` | Create a film, optionally from local videos |
| `npm run film -- check NAME` | Compile the film, check its timing and assets, and draw each scene's first and last frames |
| `npm run film -- stills NAME --at=0,24` | Save chosen frames as PNG files |
| `npm run film -- preview NAME [--range=0:48]` | Publish a half-size preview to the player |
| `npm run film -- export NAME --require-previewed` | Render at full size into `output/films/NAME/` |

`--require-previewed` refuses to export unless the latest preview covers the whole film and was made from the same inputs. It cannot tell whether anyone watched it.

The [film guide](library/guides/films.md) covers scenes, clips, sound and drawing. To skip npm, run `sh scripts/film.sh check umbra`.

## Connect your agent

The agent needs permission to run commands and write files in this repository. It should read [AGENTS.md](AGENTS.md) for the project's principles and the [edit-preview skill](.agents/skills/edit-preview/SKILL.md) for the workflow.

MCP is optional. While the server is running, it offers the same skill plus the current preview location as read-only resources.

| Host | Setup |
|---|---|
| [Codex](https://developers.openai.com/codex/mcp/) | Trust this project and open a new thread. [Project settings](.codex/config.toml) register `edit`. Check with `codex mcp get edit`. |
| [Claude Code](https://code.claude.com/docs/en/mcp) | Start it in this repository and approve the [project server](.mcp.json). Check with `claude mcp get edit`. |
| Other local MCP clients | Add a Streamable HTTP server named `edit` at `http://127.0.0.1:4317/mcp`. |

## Use another renderer

Render to a hidden file in `.edit/previews/`, check it, then rename it to a new name such as `review-003.mp4`. The player checks for new files every second and keeps the old picture until the new one is ready. The [architecture guide](library/guides/architecture.md#the-handoff) lists the accepted filenames.

## Safety

Film code is ordinary Rust that runs with your permissions, so only build films you trust. The server never runs film code and only listens on this machine. Any local program can read files in `.edit/previews/`, so keep private source media elsewhere.

## Repository map

| Path | Purpose |
|---|---|
| [cli](cli/src/lib.rs) | The film tool: import, compile, plan, draw, mix, encode, verify and publish |
| [engine](engine/src/lib.rs) | Exact frame timing and motion curves used by films, plus an experimental clip track that films do not use yet |
| [server](server/src/main.rs) | Local server for the player, previews and read-only MCP resources |
| [web](web/src/) | The React player |
| [films](films/) | Film source code and assets |
| [library](library/README.md) | Guides, plus local research notes |
| `.edit/` | Generated previews, plans, reports and stills |
| `output/films/` | Full-size exports |
| `build/` | Compiled code and test results |

Git ignores the last three.

## Development

| Command | Result |
|---|---|
| `npm run dev` | Run the player with live reload at [127.0.0.1:5173](http://127.0.0.1:5173/) and the server on 4317 |
| `npm run build` | Type-check and build everything |
| `npm test` | Run the Rust, film, browser and MCP tests. Needs Node 24+, Chrome and the [native libraries](library/guides/engine.md#run). |

Restart the server after changing Rust code or the skill, which is built into it.
