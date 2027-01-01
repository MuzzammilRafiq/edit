# Writing a film

A film is a Rust function that returns scenes in order. Each scene sets its own length in frames, so changing one moves everything after it. `edit guide` prints this page.

```rust
use edit_film::{Clip, Film, Result, Scene};

mod title;

fn main() -> Result<()> {
    edit_film::main(film)
}

fn film() -> Film {
    Film::new([1920, 1080], [24, 1])
        .asset("take1", "video", "footage/take1.mp4")
        .asset("Inter", "font", "fonts/inter.woff2")
        .scene(Scene::new("hello", 48).clip(Clip::new("take1", 12)))
        .scene(Scene::new("answer", 96).clip(Clip::new("take1", 240)).draw(title::draw))
}
```

`Film::new` takes the size in pixels and the frame rate as a fraction, such as `[30000, 1001]` for 29.97. Both sizes must be even. Asset kinds are `video`, `audio`, `image` and `font`, with paths inside `assets/`.

## Cutting footage

`Clip::new("take1", 12)` starts at frame 12 of the recording, counted at the film's frame rate. To go from seconds to frames, multiply by the frame rate. The film above plays frames 12 to 59, skips to frame 240 and plays 96 more.

- **Remove a part:** use two scenes with a gap between their source frames.
- **Reorder:** reorder the scenes.
- **Change a clip:** make it a variable first, then set its fields.

```rust
let mut clip = Clip::new("take1", 240);
clip.speed = 1.5;          // 0.05 to 100. Sound keeps its pitch
clip.fit = "cover".into(); // contain (default), cover or fill
clip.sound.volume = 0.8;
clip.sound.fade_in = 0.2;  // seconds
clip.sound.fade_out = 0.2;
clip.muted = false;
```

## Sound

Clips play their own sound unless muted. Add `.soundtrack("music")` for one file under the whole film, or place a layer at an exact frame:

```rust
let mut voice = Track::new("voice", 24, 96); // starts at film frame 24, lasts 96 frames
voice.from = 48;                             // skip the first 48 frames of the file
voice.sound.volume = 0.6;
// then .audio(voice)
```

## Drawing

A scene can have a clip, a drawing function or both. The clip is drawn first. Each frame starts black.

```rust
use edit_film::{Frame, Result};

pub fn draw(f: &Frame) -> Result<()> {
    let c = &f.ctx;
    c.set_font_face(f.font("Inter")?);
    c.set_font_size(80.0);
    c.set_source_rgba(1.0, 1.0, 1.0, f.ease(0.3, 0.6)); // fade in over 0.6 s, from 0.3 s
    let text = "A quiet morning";
    let size = c.text_extents(text)?;
    c.move_to((f.width - size.width()) / 2.0 - size.x_bearing(), 950.0);
    c.show_text(text)?;
    Ok(())
}
```

`f.ctx` is a [Cairo](https://docs.rs/cairo-rs/0.21) context with shapes, gradients, text, masks and transforms. Use `edit_film::cairo` for its types. Draw in the film's full size. Previews scale down by themselves. Text does not wrap, so measure long lines and split them.

| On `f` | Meaning |
|---|---|
| `width`, `height` | Film size |
| `frame`, `seconds`, `frames` | Position in this scene, and its length in frames |
| `global_frame`, `global_seconds`, `total_frames` | The same for the whole film |
| `clip_seconds` | Position in the scene's recording, if it has a clip |
| `ease(start, duration)` | Smooth 0 to 1, in scene seconds |
| `global_ease(start, duration)` | The same in film seconds |
| `font(id)`, `image(id)` | A declared asset |
| `video(id, seconds)` | The picture at that second of a recording |
| `draw_fit(&picture, fit, opacity)` | Draw a picture over the whole frame |

`edit_film::motion` has more curves. `Bezier::SNAP.at(progress)` starts fast and settles. `Bezier::WHIP` and `Bezier::EXIT` also take progress from 0 to 1.

**Dissolve between two shots.** Hide the clip so you can draw it yourself. Its sound still plays.

```rust
let mut next = Clip::new("take2", 0);
next.visible = false;
// .scene(Scene::new("dissolve", 24).clip(next).draw(dissolve))

fn dissolve(f: &Frame) -> Result<()> {
    f.draw_fit(&f.video("take1", 10.0 + f.seconds)?, "cover", 1.0)?;
    f.draw_fit(&f.video("take2", f.clip_seconds.unwrap())?, "cover", f.ease(0.0, 1.0))
}
```

For randomness, start from a fixed seed inside the function so every render matches. Add other Rust libraries with `cargo add` when they help.

## Commands

In a trusted project, leave `edit play` running while editing. The monitor follows saved source and asset changes, preserves the playhead and requests frames as needed. Live playback can reduce resolution or skip frames to keep up with audio. Use `edit play --files` for a verified MP4 or an alternate renderer. Only a full `edit preview` satisfies the export check.

```sh
edit check
edit stills --at=0,47,48
edit preview --range=36:60
edit preview
edit export --require-previewed
```

`check` draws the first and last frame of every scene. `stills` without options saves the start, middle and end of each scene to `.edit/stills/`. The end of a range is not included. `--require-previewed` refuses to export if the film changed since its last full preview. It cannot tell whether anyone watched it.

If a command fails, `.edit/report.json` names the step, file, line, scene and frame where known.

## Using another renderer

Write the finished video to a hidden file in `previews/`, such as `.draft.mp4`. Check its length, picture and sound with `ffprobe`, then rename it to a new name such as `review-003.mp4`. Names use letters, numbers, dots, dashes and underscores, and end in `.mp4` or `.webm`. The `edit play --files` player shows the newest file.
