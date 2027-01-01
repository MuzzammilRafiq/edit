use edit_film::{Clip, Film, Result, Scene};

mod corona;
mod light;

fn main() -> Result<()> {
    edit_film::main(film)
}

/// One 56-second take cut to three moments. Each clip starts at a source frame.
/// The gaps between them are the cuts.
fn film() -> Film {
    let mut corona_clip = Clip::new("eclipse", 600);
    corona_clip.speed = 1.5;
    Film::new([1280, 720], [30000, 1001])
        .asset("eclipse", "video", "footage/eclipse.mp4")
        .asset("EBGaramond", "font", "fonts/EBGaramond-400.woff2")
        .scene(Scene::new("diamond-ring", 150).clip(Clip::new("eclipse", 180)))
        .scene(
            Scene::new("corona", 105)
                .clip(corona_clip)
                .draw(corona::draw),
        )
        .scene(
            Scene::new("light-returns", 165)
                .clip(Clip::new("eclipse", 1454))
                .draw(light::draw),
        )
}
