use edit_film::{Frame, Result};
pub fn draw(f: &Frame) -> Result<()> {
    super::eclipse::draw(f)?;
    super::titles::draw(f, 1., f.ease(0.55, 1.3))
}
