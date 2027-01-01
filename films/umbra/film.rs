use edit_film::{Film, Scene};

#[path = "scenes/approach.rs"]
mod approach;
#[path = "shared/eclipse.rs"]
mod eclipse;
#[path = "shared/titles.rs"]
mod titles;
#[path = "scenes/totality.rs"]
mod totality;

pub fn film() -> Film {
    Film::new([1920, 1080], [24, 1])
        .asset("EBGaramond", "font", "fonts/EBGaramond-400.woff2")
        .asset("Inter", "font", "fonts/inter.woff2")
        .scene(Scene::new("approach", 72).draw(approach::draw))
        .scene(Scene::new("totality", 72).draw(totality::draw))
}
