use edit_film::{Frame, Result, cairo::Context, motion::Bezier};
fn centered(c: &Context, text: &str, x: f64, y: f64) -> Result<()> {
    let bounds = c.text_extents(text)?;
    c.move_to(
        x - bounds.x_bearing() - bounds.width() / 2.,
        y - bounds.y_bearing() - bounds.height() / 2.,
    );
    c.show_text(text)?;
    Ok(())
}
pub fn draw(f: &Frame, title: f64, caption: f64) -> Result<()> {
    let t = f.global_seconds;
    let c = &f.ctx;
    c.set_font_face(f.font("EBGaramond")?);
    c.set_font_size(136.);
    for (i, letter) in "UMBRA".chars().enumerate() {
        let i = i as f64;
        let u = Bezier::SNAP.at((t - 0.12 * i) / 1.25);
        let alpha = (0.92 + 0.08 * u) * title;
        let x = 960. + (i - 2.) * (194. + 5. * t);
        let y = 520. + 22. * (1. - u);
        let text = letter.to_string();
        c.set_source_rgba(0.035, 0.027, 0.075, alpha * 0.5);
        centered(c, &text, x, y + 3.)?;
        c.set_source_rgba(1., 0.973, 0.922, alpha);
        centered(c, &text, x, y)?;
    }
    c.set_font_face(f.font("Inter")?);
    c.set_font_size(19.);
    c.set_source_rgba(1., 0.773, 0.584, caption);
    centered(c, "A   S T U D Y   O F   L I G H T", 960., 928.)
}
