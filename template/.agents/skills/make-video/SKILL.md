---
name: make-video
description: Make, cut, change, preview or export the video in this project. Use for footage edits, titles, captions, sound, motion graphics and final renders.
---

Keep creative decisions in the conversation. If the request is open, make a sensible first version and show it. Ask only when a wrong guess would waste real work.

1. **Start the player.** Run `edit play` in the background and give the user the address it prints. For trusted Rust projects it compiles on save and updates the current frame automatically. For other renderers use `edit play --files`.
2. **Look at the material.** Run `edit probe FILE` for size, frame rate and duration. To see what happens in a recording, run `edit stills` with frames spread across it and open the images. Copy new files into the right folder under `assets/`.
3. **Write the film.** Run `edit guide` once before your first change. Replace the placeholder scene if there is one.
4. **Check it.** Run `edit check`. If it fails, fix the reported file and line. Details are in `.edit/report.json`.
5. **Look at it.** Run `edit stills --at=0,24` with the frames that matter: both sides of each cut, and titles when fully visible. Open the images. Look for cut-off text, poor contrast, wrong shots and black frames.
6. **Preview.** Tell the user what changed and where to look in the live monitor. No MP4 is needed for iteration. If they request a verified draft, run `edit preview` and give them the address from `edit play --files`. Use `--range=START:END` for an excerpt and identify it as such.
7. **Export when asked.** Run `edit preview`, show the full draft with `edit play --files`, let the user approve it, then run `edit export --require-previewed`. Give them the full path of the file in `output/`.

Commit with Git after each version the user likes, so an earlier cut is easy to bring back.
