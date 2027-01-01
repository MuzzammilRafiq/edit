# Working on a film

Start with [Umbra’s film.ts](umbra/film.ts) or import local footage with `npm run film -- new NAME /path/to/video.mp4`. `film.ts` is the single source of truth for scene order, durations, frame rate, canvas size, asset names and audio tracks. Change the program in `film.ts` or the relevant scene module to change the picture or sound. The monitor stays the same for every film.

## Where to edit

| Request | File or folder |
|---|---|
| “Import a recording into a new film” | Run `npm run film -- probe video.mp4` then `npm run film -- new my-film video.mp4`. |
| “Cut out a section of footage” | Split the scene in `film.ts` into two scenes with updated `frames` and `clip.from`. Audio follows automatically. |
| “Reorder shots” | Reorder entries in `scenes` in `film.ts`. Picture and clip audio move together. |
| “Hold a shot for another second” | Increase `frames` in `film.ts`. At 24 fps add 24. The compiler shifts downstream scenes. |
| “Add captions, logos or graphics over footage” | Keep `clip` on the scene and add `draw` to paint overlays on top. |
| “Transform or transition footage manually” | Set `clip.visible = false` to keep synced clip audio while drawing via `await f.video(id, f.clipSeconds!)` and `f.drawFit(...)`. |
| “Add background music or SFX” | Declare the audio asset in `assets` and place it in `audio: [{ asset, at, from, frames, volume, fadeIn, fadeOut }]`. |
| “Check framing before a full render” | Run `npm run film -- stills my-film` and inspect the PNGs in `.edit/build/my-film/stills/`. |
| “Check a join” | Read `.edit/build/my-film/plan.json` and render `--range=START:END` covering both sides. |
| “Make the final movie” | Run `npm run film -- export my-film` (add `--require-reviewed` to ensure inputs match the latest full preview). |

## Commands

From the repository root, install the [engine prerequisites](../engine/README.md#run) once. Open the playback monitor with `npm start` (or `npm run dev`). The host agent runs these commands independently of the viewer.

```sh
npm run film -- probe /path/to/clip.mp4
npm run film -- new my-film [/path/to/clip1.mp4 /path/to/clip2.mp4 ...]
npm run film -- check my-film
npm run film -- stills my-film [--at=0,24,48 | --scene=opening | --range=12:36]
npm run film -- preview my-film --scene=opening
npm run film -- preview my-film --range=24:48
npm run film -- preview my-film
npm run film -- export my-film [--require-reviewed]
```

`new` creates `films/my-film/` and refuses to overwrite an existing folder. With no media arguments it scaffolds a renderable motion-graphics opening. With local media arguments it copies originals intact into `assets/` and generates a `film.ts` with `clip` scenes ready to check, preview and edit. IDs start with an ASCII letter or digit and can contain hyphens or underscores.

```text
films/my-film/
  film.ts           settings, asset declarations, audio tracks and scene order
  scenes/
    opening.ts      normal TypeScript drawing functions for shots and overlays
  shared/           reusable typography, transitions, palettes and helpers
  assets/           copied originals under footage/, audio/, images/, fonts/

.edit/build/my-film/plan.json           computed timing and asset inventory
.edit/build/my-film/report.json         sequence, SHA-256 fingerprint, checks, review match and failure location
.edit/build/my-film/latest-preview.json most recent published preview for export verification
.edit/build/my-film/stills/             lossless PNG frames for visual inspection
.edit/previews/                         review copies picked up by the monitor
output/films/my-film/                   separate full-resolution delivery exports
```

The build plan and report are generated automatically. Never edit them to change the film. In [Umbra](umbra/film.ts), `approach` covers [0, 72) and `totality` covers [72, 144). Requested ranges use an exclusive end (`--range=60:84` renders frames 60 through 83).

## Example with footage, cuts, overlay and background music

Type definitions live in [project.ts](../engine/project.ts).

```ts
// films/my-film/film.ts
import type { Film } from '../../engine/project.ts'
import { caption } from './scenes/caption.ts'

export default {
  size: [1920, 1080],
  rate: [24, 1],
  assets: {
    take1: { kind: 'video', file: 'footage/take1.mp4' },
    music: { kind: 'audio', file: 'audio/music.mp3' },
    mark: { kind: 'image', file: 'images/mark.png' },
  },
  audio: [
    { asset: 'music', at: 0, volume: 0.2, fadeIn: 0.5, fadeOut: 1.0 },
  ],
  scenes: [
    // First 2 seconds of take1 with an overlay drawn on top of the auto-drawn clip
    { id: 'intro', frames: 48, clip: { asset: 'take1', from: 0, fit: 'cover' }, draw: caption },
    // Skip frames 48..72 (1 second cut out) and resume at frame 72 with synced audio
    { id: 'body', frames: 72, clip: { asset: 'take1', from: 72, fit: 'cover', fadeOut: 0.3 } },
  ],
} satisfies Film
```

```ts
// films/my-film/scenes/caption.ts
import type { Draw } from '../../../engine/project.ts'

export const caption: Draw = (f) => {
  // The scene's clip frame is already drawn at f.clipSeconds.
  f.ctx.globalAlpha = f.ease(0.2, 0.4)
  f.ctx.drawImage(f.image('mark'), 64, 64, 96, 96)
  f.ctx.fillStyle = '#ffffff'
  f.ctx.font = '600 56px sans-serif'
  f.ctx.fillText('Opening Shot', 64, f.height - 96)
}
```

### What the compiler guarantees

1. **Type-check & bundle.** Runs strict TypeScript checking and Vite bundling over `film.ts` and all imported modules. Compiler failures record exact file, line and column in `report.json` and leave the previous preview untouched.
2. **Plan & media validation.** Validates dimensions, rational rate, distinct scene IDs, positive frame counts, local asset paths (never escaping `assets/`), media streams, and that every scene `clip` stays within its video duration.
3. **Input fingerprinting.** Hashes the resolved plan, every imported source module, and every declared asset file (SHA-256) so previews and exports know exactly which inputs produced them.
4. **Boundary verification.** Draws every scene's first and last frame before encoding.
5. **Synchronized render, verify & guarded publish.** Encodes frames with a sample-accurate 48 kHz stereo mix across scene clips, optional `soundtrack` and layered `audio` tracks; verifies decoded video frame count and audio duration with `ffprobe`; rejects stale or superseded preview runs if newer previews were requested or inputs changed mid-render; and atomically renames finished previews into `.edit/previews/`.
6. **Delivery verification.** `export` compares the current fingerprint against `latest-preview.json`, reports any drift in `report.json` and stderr, and fails fast if `--require-reviewed` is passed without a matching full-film preview.

### Scene rules

- Use `frame`, `seconds` and `ease` for scene-local motion. Use `globalFrame`, `globalSeconds`, `totalFrames` and `globalEase` for continuous motion across cuts. Excerpts preserve both clocks.
- Compute every frame purely from the supplied time. An earlier frame may never have run. The canvas resets every frame. Layout always uses the full authored `width` and `height` even during half-resolution previews.
- A scene needs a `clip`, a `draw` function, or both. When `clip` is declared with `visible !== false`, the stage paints the clip frame before calling `draw`. Set `clip.visible = false` to take full manual control of the canvas (using `f.clipSeconds`, `await f.video(...)`, and `f.drawFit(...)`) while retaining synchronized clip audio.
- Assets resolve relative to `films/<name>/assets/`. Font asset IDs register as CSS font families.
- The program may import any browser-compatible helper modules. The local viewer still accepts completed renders from external workflows. No editing tools are exposed over MCP.
