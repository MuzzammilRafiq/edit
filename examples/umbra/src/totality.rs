use edit_film::{Frame, Result};
pub fn draw(f: &Frame) -> Result<()> {
    super::eclipse::draw(f)?;
    super::titles::draw(f, 1. - f.ease(2.1, 0.9), 1. - f.ease(1.9, 0.9))
}
