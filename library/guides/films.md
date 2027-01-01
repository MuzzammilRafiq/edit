# Making a film

Run `npm run film -- new my-film` for an animated opening, or append local video paths to import footage. The CLI copies originals into `films/my-film/assets/`. Run only trusted film code. See the [engine prerequisites](engine.md#run).

## A composition

Edit `films/my-film/film.rs`. A film is a Rust function. Each scene owns its duration in frames. The compiler places scenes in order. A clip draws before the optional drawing function.

```rust
use edit_film::{Clip, Film, Scene};

pub fn film() -> Film {
    Film::new([1920, 1080], [24, 1])
        .asset("shot", "video", "footage/take1.mp4")
        .scene(Scene::new("intro", 48).clip(Clip::new("shot", 12)).draw(|f| {
            f.ctx.set_source_rgba(1.0, 1.0, 1.0, f.ease(0.0, 0.5));
            f.ctx.set_font_size(80.0);
            f.ctx.move_to(110.0, 950.0);
            f.ctx.show_text("Opening")?;
            Ok(())
        }))
}
```

- The clip above plays source frames 12 through 59 at the film rate. Split a take into scenes to skip a section. Reorder scenes to reorder shots.
- Set `clip.from`, `clip.speed` (0.05 through 100), `clip.muted`, `clip.sound.volume`, `clip.sound.fade_in` and `clip.sound.fade_out` as needed. Fades use seconds. Use `.audio(Track::new("voice", 24, 48))` for a 48-frame layer starting at frame 24. Set `track.from` to start later in its source. Use `.soundtrack("music")` for a full-length soundtrack.
- For manual compositing, set `clip.visible = false`, sample with `f.video(id, seconds)?` and call `f.draw_fit(&image, "cover", opacity)?`. Use `f.image(id)?` and `f.font(id)?` for declared assets.
- Draw in authored coordinates. Use `f.frame` and `f.seconds` for scene time, or `f.global_frame` and `f.global_seconds` for continuous animation. Each draw starts with a fresh surface. See [Totality](../../films/totality/film.rs) for cut footage, [Umbra](../../films/umbra/film.rs) for pure drawing, the [film types](../../cli/src/plan.rs) and [frame API](../../cli/src/stage.rs).

## Check and deliver

Run these commands from the workspace root. The range end is exclusive.

```sh
npm run film -- check my-film
npm run film -- stills my-film --at=0,24
npm run film -- preview my-film --range=0:48
npm run film -- preview my-film
npm run film -- export my-film --require-previewed
```

Plans, reports and stills go under `.edit/build/my-film/`. Only completed previews reach `.edit/previews/`. Full-resolution exports go under `output/films/my-film/`. `--require-previewed` checks that the inputs match the latest full preview. It cannot tell whether a person watched it.
