use edit_film::{Frame, Result};

/// Credit the footage, then fade to black as the Sun returns.
pub fn draw(f: &Frame) -> Result<()> {
    let c = &f.ctx;
    c.set_font_face(f.font("EBGaramond")?);
    c.set_font_size(22.0);
    c.set_source_rgba(1.0, 0.96, 0.9, 0.85 * f.ease(0.4, 0.6));
    c.move_to(48.0, 676.0);
    c.show_text("Footage: NASA / Mike Toillion")?;
    c.set_source_rgba(0.0, 0.0, 0.0, f.ease(4.3, 1.1));
    c.paint()?;
    Ok(())
}
