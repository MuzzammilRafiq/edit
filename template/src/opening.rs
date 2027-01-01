use edit_film::{Frame, Result};

/// A placeholder title that rises into place.
pub fn draw(f: &Frame) -> Result<()> {
    let c = &f.ctx;
    c.set_source_rgb(0.05, 0.07, 0.10);
    c.paint()?;
    c.set_source_rgb(1.0, 0.95, 0.9);
    c.set_font_face(f.font("Inter")?);
    c.set_font_size(96.0);
    let title = "${name}";
    let bounds = c.text_extents(title)?;
    c.move_to(
        (f.width - bounds.width()) / 2.0,
        f.height / 2.0 + 45.0 - 24.0 * f.ease(0.0, 1.0),
    );
    c.show_text(title)?;
    Ok(())
}
