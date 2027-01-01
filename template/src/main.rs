use edit_film::{Film, Result, Scene};

mod opening;

fn main() -> Result<()> {
    edit_film::main(film)
}

fn film() -> Film {
    Film::new([1920, 1080], [24, 1])
        .asset("Inter", "font", "fonts/inter.woff2")
        .scene(Scene::new("opening", 72).draw(opening::draw))
}
