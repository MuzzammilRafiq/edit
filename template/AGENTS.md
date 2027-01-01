# Video project

This folder is one video, made with Edit. The video is a small Rust program: scenes in order, each with a length in frames. You write the code and run the commands. The user describes what they want in chat and watches the result in a browser player. Do not ask them to read code or run anything.

| Path | What it holds |
|---|---|
| `src/main.rs` | The video: size, frame rate, files and scene order. Put each drawn scene in its own file next to it. |
| `assets/` | Original video, sound, images and fonts |
| `previews/` | Verified drafts made by `edit preview`. Watch with `edit play --files`. |
| `output/` | Finished videos. Made by `edit export`. |
| `.edit/` | Reports, stills, playback proxies and build files. Made by `edit`. |

Use the [make-video skill](.agents/skills/make-video/SKILL.md) for any work on the video. Run `edit guide` for how to write scenes, cuts, sound and titles, and `edit help` for the commands.

Run `edit play` in a trusted project for live playback. It watches source and assets, compiles on save and refreshes the current frame. Reserve `edit preview` for a verified review file or export approval.

## Rules

- Never change, move or delete the user's originals in `assets/`. Cut by choosing which frames to play. You may add new files.
- A frame must depend only on its time. Do not use the clock, unseeded randomness or anything remembered from an earlier frame.
- Use fonts from `assets/fonts/`, so text looks the same on every computer. Inter is included.
- Only write to `previews/` and `output/` through `edit`. If you use another renderer, follow the last section of the guide.
- Say what you checked and what you could not. You can look at stills, but you have not heard the sound or watched the motion.
- Git ignores `assets/footage/` because recordings are large. Tell the user to keep their own copy.
