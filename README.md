# Edit · Make videos by directing a coding agent

Video editing is programming. In Edit, each film is a small Rust program. You describe the edit to your coding agent, and the agent writes the code. Edit compiles the film, draws the frames, mixes the sound, checks the result and shows a preview in a simple browser player. You watch it, reply in the same chat and ask for the final export when you are happy.

1. **Direct.** Tell your agent what you want, with or without footage.
2. **Write.** The agent edits `src/main.rs`. Scenes play in order, and each one sets its length in frames and has a clip, a drawing function or both. [Layers](library/guides/films.md#overlapping-pictures-and-titles) place additional videos or titles over any range of frames.
3. **Preview.** Leave `edit play` running. Changes recompile automatically and the player requests frames at the playhead.
4. **Deliver.** Review a verified draft, then export at full resolution from the same code and original media.

## What Edit is and is not

- **The code is the edit.** There is no separate project file or timeline to keep in sync. The same inputs should always give the same frames.
- **Original media stays untouched.** Importing copies footage into the film's `assets/` folder. Cuts only choose which frames to read.
- **The agent makes the creative decisions with you.** Edit has no built-in AI, chat, effect catalog or MCP editing tools.
- **The player only plays.** It can play, pause, scrub and load new previews. It has no editing or export controls.
- **Rust films are the default, not a requirement.** An agent can use any renderer and publish the result to the same player.

Edit is in early alpha. Commands and film code may change without backward compatibility.

## Quick start

For local development, install Node 24+, npm, current stable Rust (Cargo 1.91+ for the shared build cache) and the [native rendering libraries](library/guides/engine.md#run). From this repository run

```sh
npm ci
npm run playground
```

This builds Edit, links the executable into `~/.local/bin` and runs `edit init` in a new folder such as `playground/test-1`. Each project has its own Git history. The Edit repository ignores the entire `playground/` folder. Keep that bin directory on your PATH. Open the printed folder in a fresh coding agent and ask it to make a video. Try “Make a three-second title card with my name and show me the preview.”

Once built, create more projects anywhere with

```sh
edit init my-film path/to/take.mp4
cd my-film
edit play
```

**Only run `edit play` in trusted projects.** It compiles and runs Rust code automatically on save. Open the address printed by the last command. Leave it running while the agent works. Omit the footage to start with a title card. With footage, Edit copies the files into `assets/` and plays the videos in order. Back up recordings separately because Git ignores `assets/footage/`.

## Inside a film

Each folder is a standalone Cargo project. [AGENTS.md](template/AGENTS.md) and the [make-video skill](template/.agents/skills/make-video/SKILL.md) tell the agent how to work. Only build trusted projects. Rust code runs with your permissions.

| Command | Result |
|---|---|
| `edit guide` | Read the [film guide](library/guides/films.md) |
| `edit probe FILE` | Inspect media |
| `edit check` | Compile and draw scene and layer boundaries |
| `edit stills --at=0,24` | Save full-size PNGs in `.edit/stills/` |
| `edit preview` | Publish a verified draft in `previews/` |
| `edit play` | Watch the film and stream live frames and sound on loopback |
| `edit play --files` | Play completed drafts from `previews/` without executing the film |
| `edit export --require-previewed` | Write a full-resolution file to `output/` if the latest full preview matches |

Press **Space** to play or pause and **F** to toggle fullscreen. For live films and new Edit previews, use the arrow keys to step through frames or select a scene to jump to its start. The side panel lists the film’s resolution, frame rate, video and audio sources, and registered images and fonts. Hide it with the panel button for a larger picture.

The timeline below the picture shows when each scene, graphic, video layer and audio clip plays. Click or drag to scrub. Hover over a file in the side panel to highlight every use on the timeline. The timeline is read-only. Files without Edit metadata use a simple seek bar.

Choose **Copy reference** to pause and inspect the picture, timeline or controls. Hover to check the target, then click to copy it for your agent. You can also **Cmd-click** on Mac or **Ctrl-click** on Windows and Linux. Press **Esc** to cancel. A timeline reference includes the clip’s time range and original film frames. On paused live frames you can pick individual drawn layers. For a flattened preview, pick the graphic’s timeline block to identify it precisely.

Live playback uses a bounded frame cache, lower-resolution footage proxies in `.edit/proxies/` and a short lookahead. Scrubbing requests the latest position. A failed compilation leaves the previous version available. Slow effects can drop frames during playback. Pause to see the selected frame at normal monitor resolution.

For a verified review file, run `edit preview` and open the address from `edit play --files`. Live playback does not count toward `--require-previewed`. The full preview and export commands always use the original assets.

Use `--range=24:48` for frames 24 through 47 or `--scene=ID` for one scene. A preview check cannot tell whether anyone watched it. Look in `.edit/report.json` for diagnostics.

## Developing Edit

Change the engine or template here. Run `npm run playground -- demo path/to/clip.mp4` to try the user workflow in a fresh folder. Set `EDIT_PLAYGROUND` or `EDIT_BIN` to override the parent directory or link location. Fix problems here and regenerate a fresh project. Existing projects keep their own instructions and source.

This alpha uses an absolute path to this checkout's `film/` library. Changes to that library affect existing films. Moving the checkout requires updating their Cargo manifests and rebuilding the CLI. The Edit CLI shares compiled dependencies across projects and keeps final binaries under each project's `.edit/target/`. Plain Cargo builds stay local.

Run `npm run build` to rebuild the CLI and embedded player, `npm run dev` for UI development, or `npm test` for Rust, film integration and Chrome playback tests.

From [Umbra](examples/umbra/src/main.rs) or [Totality](examples/totality/src/main.rs), run `edit play`. Umbra draws an eclipse in code. Totality cuts a NASA recording into three scenes.

See the [architecture guide](library/guides/architecture.md) and [engine credits](library/guides/engine.md).
