# Writing a film

A film is a Rust function that returns scenes in order. Each scene sets its own length in frames, so changing one moves the following scenes. Layers use film time and can span cuts. `edit guide` prints this page.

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

## Overlapping pictures and titles

Use `Film::layer` for a video insert, a drawing that continues across cuts, or both. The following film shows two camera inserts over the main shot. A single title starts before the cut at frame 48 and keeps moving after it.

```rust
use edit_film::{Clip, Film, Layer, Scene};

fn film() -> Film {
    let mut left = Clip::new("wide", 0);
    let mut right = Clip::new("detail", 12);
    left.muted = true;
    right.muted = true;
    right.fit = "cover".into();

    Film::new([1920, 1080], [24, 1])
        .asset("main", "video", "footage/take1.mp4")
        .asset("wide", "video", "footage/take2.mp4")
        .asset("detail", "video", "footage/take3.mp4")
        .asset("Inter", "font", "fonts/inter.woff2")
        .scene(Scene::new("open", 48).clip(Clip::new("main", 0)))
        .scene(Scene::new("answer", 96).clip(Clip::new("main", 192)))
        .layer(Layer::new("left", 0, 120).clip(left).rect([48, 48, 480, 270]))
        .layer(Layer::new("right", 24, 96).clip(right).rect([1392, 48, 480, 270]))
        .layer(Layer::new("title", 36, 72).draw(|f| {
            f.ctx.set_font_face(f.font("Inter")?);
            f.ctx.set_font_size(72.);
            f.ctx.set_source_rgba(1., 1., 1., f.ease(0., 0.25));
            f.ctx.move_to(80. + 30. * f.seconds, 960.);
            f.ctx.show_text("Three views")?;
            Ok(())
        }))
}
```

- `Layer::new(id, start, frames)` uses film frames. The title above occupies frames 36 through 107. A layer must fit inside the film and have a unique ID. Changing a base cut leaves the layer start fixed.
- The base scene draws first. Layers draw in declaration order, with the last on top. Each draws its clip before its callback. `.opacity(0.5)` blends the entire layer at half strength. Clip audio mixes independently unless muted.
- `.rect([x, y, width, height])` sets the visible area in film pixels. The default is the whole film. Coordinates in the callback start at the rectangle's top left. `contain` leaves unused space transparent, `cover` crops and `fill` stretches.
- In a layer, `f.frame`, `f.seconds` and `f.ease` start at the layer's first frame. At the cut above the title is already 12 frames old. `f.global_frame` remains 48. A range render keeps both clocks.
- Use a layer clip for a fixed insert so Edit can scale it during decoding. Use `f.video` inside a drawing when you need the original pixels or a custom sampling function.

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
| `width`, `height` | Film size or layer rectangle size |
| `frame`, `seconds`, `frames` | Position in this scene or layer, and its length in frames |
| `global_frame`, `global_seconds`, `total_frames` | The same for the whole film |
| `clip_seconds` | Position in the current clip, if present |
| `ease(start, duration)` | Smooth 0 to 1, in local seconds |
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

`check` draws both sides of cuts and visible layer boundaries. `stills` without options saves the start, middle and end of each scene and layer to `.edit/stills/`. The end of a range is not included. `--require-previewed` refuses to export if the film changed since its last full preview. It cannot tell whether anyone watched it.

If a command fails, `.edit/report.json` names the step, file, line, scene and frame where known.

## Using another renderer

Write the finished video to a hidden file in `previews/`, such as `.draft.mp4`. Check its length, picture and sound with `ffprobe`, then rename it to a new name such as `review-003.mp4`. Names use letters, numbers, dots, dashes and underscores, and end in `.mp4` or `.webm`. The `edit play --files` player shows the newest file.
