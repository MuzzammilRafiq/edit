---
name: edit-preview
description: Create, edit, preview or export a film in Edit. Use for footage edits, motion graphics and review renders.
---

Work in film code. Preserve original media and keep creative decisions in the host conversation.

1. Inspect inputs with `npm run film -- probe FILE`. Open `films/NAME/film.rs` or run `npm run film -- new NAME [SOURCE...]`. See the [film guide](../../../library/guides/films.md) for examples.
2. Make every frame reproducible from its timestamp. Run `npm run film -- check NAME`. For failures, read `.edit/build/NAME/report.json`.
3. Inspect representative frames with `npm run film -- stills NAME --at=0,24`. Use valid frame numbers for the film.
4. Publish with `npm run film -- preview NAME`. Use `--range=START:END` for an excerpt and identify it as such. The end is exclusive. Report automated checks separately from anything you watched or heard.
5. Export on request with `npm run film -- export NAME --require-previewed`. If inputs changed or only an excerpt was previewed, flag that before delivery. Render from originals.

Other renderers can stage a hidden file in `.edit/previews/`, verify decoding, frame count and audio sync with ffprobe, then atomically rename it to a fresh name such as `review-003.mp4`. Keep source media private.
