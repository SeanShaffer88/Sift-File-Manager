//! Text widths, from the fonts that will draw the text.
//!
//! Layout asks for the advance of one character at a time, thousands of times a
//! frame, and almost always for a character it has asked about before. Each
//! answer costs a lock on egui's font atlas, so answers are remembered.

use egui::FontId;
use sift_core::scene::TextMeasure;
use std::collections::HashMap;

/// Advances remembered across frames, valid for one display scale.
#[derive(Debug, Default)]
pub struct AdvanceCache {
    /// The scale the advances were measured at. Glyphs are fitted to the pixel
    /// grid, so a different scale gives different advances.
    pixels_per_point: f32,
    /// Keyed by character and by the bits of the font size.
    advances: HashMap<(char, u32), f32>,
    hits: u64,
    misses: u64,
}

/// A directory of names in an unfamiliar script should not grow this without
/// bound; past the limit it starts again, which costs one frame of lookups.
const MAX_ENTRIES: usize = 16_384;

impl AdvanceCache {
    pub fn len(&self) -> usize {
        self.advances.len()
    }

    pub fn is_empty(&self) -> bool {
        self.advances.is_empty()
    }

    /// Lookups answered from memory, and lookups that had to ask the fonts.
    pub fn stats(&self) -> (u64, u64) {
        (self.hits, self.misses)
    }
}

/// The core's [`TextMeasure`] port, answered by an egui context's fonts.
///
/// Must be used inside a frame: egui has no fonts before its first one begins.
pub struct EguiMeasure<'a> {
    ctx: &'a egui::Context,
    cache: &'a mut AdvanceCache,
}

impl<'a> EguiMeasure<'a> {
    pub fn new(ctx: &'a egui::Context, cache: &'a mut AdvanceCache) -> EguiMeasure<'a> {
        let pixels_per_point = ctx.pixels_per_point();
        if cache.pixels_per_point != pixels_per_point {
            cache.advances.clear();
            cache.pixels_per_point = pixels_per_point;
        }
        EguiMeasure { ctx, cache }
    }
}

impl TextMeasure for EguiMeasure<'_> {
    fn advance(&mut self, ch: char, size: f32) -> f32 {
        let key = (ch, size.to_bits());
        if let Some(&width) = self.cache.advances.get(&key) {
            self.cache.hits += 1;
            return width;
        }
        self.cache.misses += 1;
        let width = self.ctx.fonts(|fonts| fonts.glyph_width(&FontId::proportional(size), ch));
        if self.cache.advances.len() >= MAX_ENTRIES {
            self.cache.advances.clear();
        }
        self.cache.advances.insert(key, width);
        width
    }
}
