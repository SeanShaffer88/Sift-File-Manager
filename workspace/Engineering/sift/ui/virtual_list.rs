//! Virtualised list: only visible rows are laid out.
const OVERSCAN: usize = 8;

pub fn visible_range(scroll: f32, viewport: f32, row_h: f32, count: usize) -> Range<usize> {
    let first = (scroll / row_h).floor() as usize;
    let visible = (viewport / row_h).ceil() as usize + 1;
    let start = first.saturating_sub(OVERSCAN);
    let end = (first + visible + OVERSCAN).min(count);
    start..end
}
