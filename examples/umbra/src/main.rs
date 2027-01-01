use edit_film::{Film, Result, Scene};

mod approach;
mod eclipse;
mod titles;
mod totality;

fn main() -> Result<()> {
    edit_film::main(film)
}

fn film() -> Film {
    Film::new([1920, 1080], [24, 1])
        .asset("EBGaramond", "font", "fonts/EBGaramond-400.woff2")
        .asset("Inter", "font", "fonts/inter.woff2")
        .scene(Scene::new("approach", 72).draw(approach::draw))
        .scene(Scene::new("totality", 72).draw(totality::draw))
}
