---
name: edit-preview
description: Author video edits, motion graphics, previews and final renders in code for the Edit playback sidebar. Use when a user asks to create, revise, review or export a video in this workspace.
---

Keep the conversation in the host agent. You own editorial decisions, code, checks and rendering. The sidebar only plays, pauses and scrubs the published preview. Edit exposes zero MCP editing tools.

## End-to-end workflow

1. **Inspect footage.** Run `npm run film -- probe FILE [FILE...]` to read resolution, rational frame rate, duration, frame count, codecs, rotation, audio streams and browser-playability warnings as JSON. Keep the user's original files untouched.
2. **Create or open a film.**
   - From local footage (videos, plus optional audio/images/fonts): `npm run film -- new NAME /path/to/a.mp4 [/path/to/b.mp4 ...]` copies originals into `films/NAME/assets/` and generates an immediately renderable `films/NAME/film.ts`.
   - From scratch (motion graphics / titles): `npm run film -- new NAME`.
   - Existing project: start at `films/NAME/film.ts` and read only the relevant modules under `scenes/` and `shared/`.
3. **Edit in code.** `films/NAME/film.ts` is the single source of truth for `size`, `rate`, `assets`, optional `audio` tracks and ordered `scenes`.
   - **Cut, trim, reorder, speed:** edit `scenes` entries with `clip: { asset, from, speed?, muted?, volume?, fadeIn?, fadeOut?, fit?, visible? }` and `frames`. Removing a middle section is two scenes with updated `from` and `frames`; reordering shots is reordering `scenes`. Clip audio stays sample-locked to picture cuts automatically.
   - **Captions, overlays, grades, graphics:** add `draw` alongside `clip` on a scene. The clip is auto-drawn first (`fit: 'contain' | 'cover' | 'fill'`), so `draw(f)` paints straight on top. Set `clip.visible = false` if `draw(f)` transforms or composites the video manually (using `await f.video(id, f.clipSeconds!)` and `f.drawFit(...)`) while keeping clip audio synchronized.
   - **Transitions & custom scenes:** omit `clip` (or combine two `await f.video(...)` calls in a transition scene) and use `f.ease(...)`, `f.globalEase(...)`, `f.bezier(...)`, `f.ctx.globalAlpha`, transforms and clipping. Every frame must compute deterministically from time alone.
   - **Audio composition:** layer music, voiceover or SFX with `audio: [{ asset, at?, from?, frames?, volume?, fadeIn?, fadeOut? }]` (mixed cleanly with scene clip audio at 48 kHz stereo without gain normalization), or use `soundtrack` for one full-length track.
   - See `films/README.md` for the full `Film`, `Scene`, `Clip`, `AudioTrack` and `Frame` API.
4. **Compile and check.** Run `npm run film -- check NAME`. It type-checks, bundles, validates assets and clip bounds, draws scene boundary frames, and writes `.edit/build/NAME/plan.json` and `.edit/build/NAME/report.json` without touching the sidebar preview.
5. **Fix errors.** On failure, read `.edit/build/NAME/report.json` (`checks` and `failure` with `stage`, `file`, `line`, `column`, `scene`, `frame`, `asset`, `message`). Fix the code and re-run `check`. Failed builds never replace the working sidebar preview.
6. **Inspect visually before full renders.** Run `npm run film -- stills NAME [--at=0,36,72 | --scene=ID | --range=START:END]` to write full-resolution PNG stills into `.edit/build/NAME/stills/` and inspect them directly for framing, text legibility, contrast and cut points.
7. **Publish previews.**
   - Targeted proof first (a single shot or a join across a cut): `npm run film -- preview NAME --scene=ID` or `npm run film -- preview NAME --range=START:END` (exclusive end). Tell the user when a preview is an excerpt.
   - Full composition review: `npm run film -- preview NAME`.
   - Each preview records a sequence number and SHA-256 input fingerprint. Stale or superseded renders are rejected before publication so an older slow render never overwrites a newer preview.
   - The player at `http://127.0.0.1:4317/` (or the `previewUrl` from `edit://preview/current`) picks up published files automatically.
8. **Iterate from feedback.** Watch/report what you verified separately from automated checks, adjust the film code in response to user notes in chat, and publish a fresh preview.
9. **Export the final video.** When the user approves and asks for delivery, check `review` in `.edit/build/NAME/report.json`. If inputs changed since the last full preview (`!matchesReviewedPreview` or `!reviewedFullFilm`), tell the user before exporting. Run `npm run film -- export NAME` (or add `--require-reviewed` to enforce an exact match with the reviewed full preview). Exports render from original sources at full authored resolution into `output/films/NAME/` and leave the sidebar preview intact.

## Publishing from a custom renderer

You are not restricted to the built-in TypeScript renderer. Any local tool (FFmpeg, Python, Rust `edit-engine`, etc.) can publish to the preview directory from `edit://preview/current` (default `.edit/previews/`):

1. Keep original media and editable project code in the workspace; stage renders to a hidden dotfile in the preview directory (e.g. `.staging.mp4`).
2. Verify decoded frame count, streams and A/V duration with `ffprobe`, and inspect key frames and audio.
3. Atomically rename into `.edit/previews/` with a fresh ASCII filename (`[a-zA-Z0-9][a-zA-Z0-9._-]*` ending in `.mp4` or `.webm`, using H.264 `yuv420p` + AAC for broad browser playback). Newest modification time wins. Never upscale a preview for delivery.
