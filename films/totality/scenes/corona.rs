use edit_film::{Frame, Result};

/// Set the title inside the dark disc of the Moon.
pub fn draw(f: &Frame) -> Result<()> {
    let c = &f.ctx;
    let alpha = f.ease(0.3, 0.8) * (1.0 - f.ease(2.8, 0.6));
    c.set_font_face(f.font("EBGaramond")?);
    for (text, size, y, opacity) in [
        ("Totality", 92.0, 375.0, 1.0),
        ("Mazatlán, Mexico", 25.0, 425.0, 0.75),
        ("April 8, 2024", 25.0, 459.0, 0.75),
    ] {
        c.set_font_size(size);
        c.set_source_rgba(1.0, 0.96, 0.9, alpha * opacity);
        let bounds = c.text_extents(text)?;
        c.move_to(f.width / 2.0 - bounds.x_bearing() - bounds.width() / 2.0, y);
        c.show_text(text)?;
    }
    Ok(())
}
