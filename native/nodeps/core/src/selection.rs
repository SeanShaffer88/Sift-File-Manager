//! Selection: the part of a file manager that has to be *exactly* right.
//!
//! Multi-select is where file managers quietly differ and where users lose work:
//! shift-click extending from the wrong anchor, an invert that skips rows, a
//! select-all that keeps a stale anchor after the listing changed. All of it is
//! pure arithmetic over indices, which means it can be tested properly — so it is
//! kept out of the paint code on purpose.
//!
//! Storage is a `Vec<bool>` rather than a set: membership is the hot question
//! (`contains` runs for every visible row on every frame), and one flag per row
//! answers it in one load. The cost is resizing when the listing changes, which
//! happens on rebuild, not on paint.
//!
//! A flag per row has a trap, though: "deselect everything" and "which rows are
//! selected?" naively visit every flag, and both happen on every key press —
//! moving the cursor is a deselect-all followed by a select-one, and the status
//! bar then totals the selection. In a folder of a hundred thousand files that is
//! three hundred thousand flags per arrow key to move one highlight. So the
//! selection also remembers a range that contains every selected row ([`span`]),
//! and those two operations visit only that range.
//!
//! [`span`]: Selection

#[derive(Debug, Clone, Default)]
pub struct Selection {
    bits: Vec<bool>,
    count: usize,
    /// A range of rows, both ends included, that contains every selected row;
    /// `None` exactly when nothing is selected.
    ///
    /// It is never too small. It can be larger than necessary: deselecting a row
    /// at its edge does not shrink it. That is a deliberate trade — keeping it
    /// exact would mean searching for the new edge — and it costs nothing in
    /// correctness, because the flags remain the truth and this only says where
    /// to look.
    span: Option<(usize, usize)>,
    /// Where a shift-click range starts.
    anchor: Option<usize>,
    /// The row the keyboard drives; also the last one clicked.
    lead: Option<usize>,
}

impl PartialEq for Selection {
    /// Equal when the same rows are selected with the same anchor and lead.
    /// `span` is a hint about where to look, not part of the value: two equal
    /// selections can have arrived at different hints.
    fn eq(&self, other: &Selection) -> bool {
        self.bits == other.bits && self.anchor == other.anchor && self.lead == other.lead
    }
}

impl Eq for Selection {}

impl Selection {
    pub fn new(len: usize) -> Selection {
        Selection { bits: vec![false; len], count: 0, span: None, anchor: None, lead: None }
    }

    pub fn len(&self) -> usize {
        self.bits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn count(&self) -> usize {
        self.count
    }

    pub fn contains(&self, i: usize) -> bool {
        self.bits.get(i).copied().unwrap_or(false)
    }

    pub fn lead(&self) -> Option<usize> {
        self.lead
    }

    pub fn anchor(&self) -> Option<usize> {
        self.anchor
    }

    /// The part of the flags that can hold a selected row, as a half-open range.
    /// Clamped to the flags that exist, so slicing with it cannot panic even if
    /// the hint were ever wrong.
    fn span_range(&self) -> std::ops::Range<usize> {
        match self.span {
            Some((lo, hi)) => {
                let end = hi.saturating_add(1).min(self.bits.len());
                lo.min(end)..end
            }
            None => 0..0,
        }
    }

    /// Selected indices, ascending — the order an operation acts in. Costs the
    /// extent of the selection, not the length of the listing.
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        let range = self.span_range();
        let first = range.start;
        self.bits[range].iter().enumerate().filter(|(_, &b)| b).map(move |(i, _)| first + i)
    }

    fn set(&mut self, i: usize, on: bool) {
        if i >= self.bits.len() || self.bits[i] == on {
            return;
        }
        self.bits[i] = on;
        if on {
            self.count += 1;
            self.span = Some(self.span.map_or((i, i), |(lo, hi)| (lo.min(i), hi.max(i))));
        } else {
            self.count -= 1;
            if self.count == 0 {
                self.span = None;
            }
        }
    }

    /// Deselect every row, visiting only the rows that could be selected.
    fn wipe(&mut self) {
        let range = self.span_range();
        self.bits[range].fill(false);
        self.span = None;
        self.count = 0;
    }

    /// Resize for a new listing. Selection is dropped when the row count changes,
    /// because keeping it would mean selecting a *different* file after a filter —
    /// the kind of silent surprise that ends with the wrong file deleted.
    pub fn resize(&mut self, len: usize) {
        if self.bits.len() == len {
            return;
        }
        *self = Selection::new(len);
    }

    pub fn clear(&mut self) {
        self.wipe();
        self.anchor = None;
        self.lead = None;
    }

    /// Right-click on a row that is already selected: the selection stays as it
    /// is, and the row becomes the one the keyboard drives. A command about one
    /// item, such as rename or open, is then about the row that was pointed at
    /// and not about whichever row was clicked last.
    pub fn focus(&mut self, i: usize) {
        if self.contains(i) {
            self.lead = Some(i);
        }
    }

    /// Plain click: exactly one row, and it becomes the anchor.
    pub fn select_only(&mut self, i: usize) {
        if i >= self.bits.len() {
            return;
        }
        self.clear();
        self.set(i, true);
        self.anchor = Some(i);
        self.lead = Some(i);
    }

    /// Ctrl-click: toggle one row. The anchor moves to it only if it was added,
    /// so a following shift-click extends from the row the user last added — the
    /// behaviour Explorer has.
    pub fn toggle(&mut self, i: usize) {
        if i >= self.bits.len() {
            return;
        }
        let now_on = !self.contains(i);
        self.set(i, now_on);
        self.lead = Some(i);
        if now_on {
            self.anchor = Some(i);
        }
    }

    /// Shift-click: select everything between the anchor and `i`, inclusive, and
    /// drop everything outside that range. With no anchor it behaves as a plain
    /// click.
    pub fn extend_to(&mut self, i: usize) {
        if i >= self.bits.len() {
            return;
        }
        let Some(a) = self.anchor else {
            self.select_only(i);
            return;
        };
        let (lo, hi) = if a <= i { (a, i) } else { (i, a) };
        self.wipe();
        for k in lo..=hi {
            self.set(k, true);
        }
        // The anchor stays put: a second shift-click must re-extend from the same
        // place, not from wherever the previous one landed.
        self.anchor = Some(a);
        self.lead = Some(i);
    }

    /// Ctrl+A.
    pub fn select_all(&mut self) {
        self.bits.fill(true);
        self.count = self.bits.len();
        self.span = self.bits.len().checked_sub(1).map(|last| (0, last));
        if self.anchor.is_none() && !self.bits.is_empty() {
            self.anchor = Some(0);
            self.lead = Some(0);
        }
    }

    /// Ctrl+I: everything that was not selected. The anchor is cleared because
    /// there is no meaningful single range to extend from afterwards.
    pub fn invert(&mut self) {
        if self.bits.is_empty() {
            return;
        }
        self.bits.iter_mut().for_each(|b| *b = !*b);
        self.count = self.bits.iter().filter(|b| **b).count();
        self.anchor = None;
        self.lead = self.bits.iter().position(|b| *b);
        // Inverting visits every row anyway, so the exact extent is free.
        self.span = self.lead.zip(self.bits.iter().rposition(|b| *b));
    }

    /// Keyboard movement. Returns whether the lead moved, so the caller knows
    /// whether to request a scroll.
    ///
    /// `shift` extends from the anchor; without it the selection collapses to the
    /// new row. Movement clamps rather than wrapping: a file list that jumps from
    /// the bottom back to the top when you hold Down loses the user's place.
    pub fn move_lead(&mut self, delta: isize, shift: bool, len: usize) -> bool {
        if len == 0 {
            return false;
        }
        self.resize(len);
        let target = match self.lead {
            None => 0,
            Some(l) => {
                let t = l as isize + delta;
                t.clamp(0, len as isize - 1) as usize
            }
        };
        if Some(target) == self.lead {
            return false;
        }
        if shift {
            if self.anchor.is_none() {
                self.anchor = self.lead.or(Some(0));
            }
            self.extend_to(target);
        } else {
            self.select_only(target);
        }
        true
    }

    /// Carry the selection across a change of display order.
    ///
    /// Rows are selected by position, but a position only means something for one
    /// ordering. `old_order` and `new_order` map positions to entry indices (below
    /// `universe`); an entry that is still displayed stays selected at its new
    /// position, and one that was filtered out is dropped. Re-sorting therefore
    /// keeps the same *files* selected rather than the same row numbers.
    pub fn remapped(&self, old_order: &[u32], new_order: &[u32], universe: usize) -> Selection {
        let mut out = Selection::new(new_order.len());
        if self.count == 0 && self.lead.is_none() && self.anchor.is_none() {
            return out;
        }
        const GONE: u32 = u32::MAX;
        let mut new_pos = vec![GONE; universe];
        for (pos, &entry) in new_order.iter().enumerate() {
            if let (Some(slot), Ok(pos)) = (new_pos.get_mut(entry as usize), u32::try_from(pos)) {
                *slot = pos;
            }
        }
        let map = |old: usize| -> Option<usize> {
            let entry = *old_order.get(old)?;
            let pos = *new_pos.get(entry as usize)?;
            (pos != GONE).then_some(pos as usize)
        };
        for old in self.iter() {
            if let Some(new) = map(old) {
                out.set(new, true);
            }
        }
        out.anchor = self.anchor.and_then(map);
        out.lead = self.lead.and_then(map);
        out
    }

    /// The row indices that an action would apply to, ascending. Empty when
    /// nothing is selected, which callers must treat as "act on nothing", not
    /// "act on everything".
    pub fn action_targets(&self) -> Vec<usize> {
        self.iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focusing_a_selected_row_moves_the_lead_and_nothing_else() {
        let mut s = Selection::new(10);
        s.select_only(3);
        s.toggle(5);
        s.toggle(7);
        assert_eq!(s.lead(), Some(7));
        s.focus(3);
        assert_eq!(s.action_targets(), vec![3, 5, 7], "the selection is as it was");
        assert_eq!(s.lead(), Some(3));
        s.focus(4);
        assert_eq!(s.lead(), Some(3), "a row that is not selected is not focused this way");
        assert_eq!(s.count(), 3);
    }

    #[test]
    fn plain_click_replaces_the_selection() {
        let mut s = Selection::new(10);
        s.select_only(3);
        s.select_only(7);
        assert_eq!(s.count(), 1);
        assert!(s.contains(7));
        assert!(!s.contains(3));
        assert_eq!(s.anchor(), Some(7));
        assert_eq!(s.lead(), Some(7));
    }

    #[test]
    fn ctrl_click_toggles_and_moves_the_anchor_only_when_adding() {
        let mut s = Selection::new(10);
        s.select_only(2);
        s.toggle(5);
        assert_eq!(s.count(), 2);
        assert_eq!(s.anchor(), Some(5), "anchor follows the last added row");
        s.toggle(5);
        assert_eq!(s.count(), 1);
        assert_eq!(s.anchor(), Some(5), "removing does not move the anchor back");
        assert_eq!(s.lead(), Some(5));
    }

    #[test]
    fn shift_click_selects_the_inclusive_range_and_drops_the_rest() {
        let mut s = Selection::new(10);
        s.select_only(4);
        s.toggle(9); // anchor 9
        s.extend_to(2); // backwards
        assert_eq!(s.iter().collect::<Vec<_>>(), vec![2, 3, 4, 5, 6, 7, 8, 9]);
        assert_eq!(s.anchor(), Some(9), "anchor survives the extension");
        // A second extension re-extends from the same anchor, not from the last
        // hit — the classic bug this test exists for.
        s.extend_to(6);
        assert_eq!(s.iter().collect::<Vec<_>>(), vec![6, 7, 8, 9]);
    }

    #[test]
    fn shift_click_without_an_anchor_behaves_as_a_plain_click() {
        let mut s = Selection::new(5);
        s.extend_to(2);
        assert_eq!(s.count(), 1);
        assert!(s.contains(2));
    }

    #[test]
    fn select_all_and_invert() {
        let mut s = Selection::new(5);
        s.select_all();
        assert_eq!(s.count(), 5);
        s.invert();
        assert_eq!(s.count(), 0);
        assert_eq!(s.lead(), None);
        s.select_only(1);
        s.invert();
        assert_eq!(s.iter().collect::<Vec<_>>(), vec![0, 2, 3, 4]);
        assert_eq!(s.anchor(), None, "invert leaves no single range to extend from");
    }

    #[test]
    fn keyboard_movement_clamps_and_does_not_wrap() {
        let mut s = Selection::new(4);
        // From no lead, any movement lands on the first row.
        assert!(s.move_lead(1, false, 4));
        assert_eq!(s.lead(), Some(0), "no lead yet means start at the top");
        // Up from the top is a clamp, and a clamp is not a movement: the caller
        // must not be told to scroll.
        assert!(!s.move_lead(-1, false, 4), "clamped at the top, so no movement");
        assert_eq!(s.lead(), Some(0));
        assert!(!s.move_lead(-1, false, 4), "no movement means no scroll request");
        s.select_only(3);
        assert!(!s.move_lead(1, false, 4), "clamped at the bottom");
        assert!(s.move_lead(-2, false, 4));
        assert_eq!(s.lead(), Some(1));
    }

    #[test]
    fn shift_arrow_extends_from_the_anchor() {
        let mut s = Selection::new(6);
        s.select_only(2);
        s.move_lead(2, true, 6);
        assert_eq!(s.iter().collect::<Vec<_>>(), vec![2, 3, 4]);
        s.move_lead(-3, true, 6);
        assert_eq!(s.iter().collect::<Vec<_>>(), vec![1, 2]);
    }

    #[test]
    fn resizing_a_changed_listing_drops_stale_selection() {
        // Row 2 of the old listing is not row 2 of the new one, and acting on a
        // stale index is how the wrong file gets deleted.
        let mut s = Selection::new(10);
        s.select_only(2);
        s.resize(4);
        assert_eq!(s.count(), 0);
        assert_eq!(s.len(), 4);
        assert_eq!(s.action_targets(), Vec::<usize>::new());
        // Same length is not a change.
        s.select_only(1);
        s.resize(4);
        assert_eq!(s.count(), 1);
    }

    #[test]
    fn a_selection_follows_its_entries_through_a_reorder() {
        // Four entries shown in order 0,1,2,3; rows 1 and 3 selected, lead on 3.
        let mut s = Selection::new(4);
        s.select_only(1);
        s.toggle(3);
        let old = [0u32, 1, 2, 3];
        // Reversed: entry 3 is now row 0, entry 1 is row 2.
        let new = [3u32, 2, 1, 0];
        let r = s.remapped(&old, &new, 4);
        assert_eq!(r.iter().collect::<Vec<_>>(), vec![0, 2]);
        assert_eq!(r.lead(), Some(0));
        assert_eq!(r.anchor(), Some(0));
        assert_eq!(r.count(), 2);
    }

    #[test]
    fn entries_filtered_out_leave_the_selection() {
        let mut s = Selection::new(4);
        s.select_all();
        s.toggle(2); // rows 0, 1, 3 remain; lead 2, anchor still 0
        let old = [0u32, 1, 2, 3];
        let new = [1u32, 3]; // entries 0 and 2 no longer match the filter
        let r = s.remapped(&old, &new, 4);
        assert_eq!(r.len(), 2);
        assert_eq!(r.iter().collect::<Vec<_>>(), vec![0, 1]);
        assert_eq!(r.lead(), None, "the lead was on a row that is gone");
        assert_eq!(r.anchor(), None);
        // Indices outside the universe are ignored rather than trusted.
        let weird = s.remapped(&old, &[9, 1], 4);
        assert_eq!(weird.iter().collect::<Vec<_>>(), vec![1]);
    }

    #[test]
    fn an_empty_selection_remaps_to_an_empty_one_of_the_new_length() {
        let s = Selection::new(3);
        let r = s.remapped(&[0, 1, 2], &[2, 0], 3);
        assert_eq!((r.len(), r.count(), r.lead()), (2, 0, None));
    }

    /// What the flags say, by visiting every one of them: the slow, obviously
    /// correct answer that the fast paths must agree with.
    fn selected_the_slow_way(s: &Selection) -> Vec<usize> {
        (0..s.bits.len()).filter(|&i| s.bits[i]).collect()
    }

    fn assert_consistent(s: &Selection, after: &str) {
        let truth = selected_the_slow_way(s);
        assert_eq!(s.count(), truth.len(), "count after {after}");
        assert_eq!(s.iter().collect::<Vec<_>>(), truth, "iter after {after}");
        assert_eq!(s.action_targets(), truth, "action targets after {after}");
        assert_eq!(s.is_empty(), truth.is_empty(), "is_empty after {after}");
        match (s.span, truth.first(), truth.last()) {
            (None, None, None) => {}
            (Some((lo, hi)), Some(&first), Some(&last)) => {
                assert!(lo <= first && last <= hi, "span {lo}..={hi} misses {first}..={last} after {after}");
                assert!(hi < s.bits.len(), "span {lo}..={hi} runs past {} rows after {after}", s.bits.len());
            }
            (span, _, _) => panic!("span {span:?} with {} rows selected after {after}", truth.len()),
        }
        for i in [0, 1, s.bits.len() / 2, s.bits.len().saturating_sub(1), s.bits.len(), usize::MAX] {
            assert_eq!(s.contains(i), truth.contains(&i), "contains({i}) after {after}");
        }
        if let Some(lead) = s.lead() {
            assert!(lead < s.bits.len(), "lead {lead} is not a row after {after}");
        }
    }

    #[test]
    fn the_fast_paths_agree_with_the_flags_under_any_sequence_of_operations() {
        // A small generator, so the sequence is the same on every run and a
        // failure can be reproduced from the step number alone.
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = move |bound: usize| -> usize {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % bound.max(1) as u64) as usize
        };

        let mut s = Selection::new(40);
        assert_consistent(&s, "new");
        for step in 0..20_000 {
            let len = s.len();
            // Indices run a little past the end on purpose.
            let i = next(len + 3);
            let what = match next(12) {
                0 | 1 => {
                    s.select_only(i);
                    "select_only"
                }
                2 | 3 => {
                    s.toggle(i);
                    "toggle"
                }
                4 | 5 => {
                    s.extend_to(i);
                    "extend_to"
                }
                6 => {
                    s.select_all();
                    "select_all"
                }
                7 => {
                    s.invert();
                    "invert"
                }
                8 => {
                    s.clear();
                    "clear"
                }
                9 | 10 => {
                    let delta = next(9) as isize - 4;
                    s.move_lead(delta, next(2) == 0, len);
                    "move_lead"
                }
                _ => {
                    // A new listing, sometimes empty, sometimes one row.
                    s.resize([0, 1, 2, 7, 40, 300][next(6)]);
                    "resize"
                }
            };
            assert_consistent(&s, &format!("step {step}: {what}({i}) on {len} rows"));
        }
    }

    #[test]
    fn moving_the_cursor_does_not_visit_the_whole_listing() {
        // The property the span exists for, stated as what it visits rather than
        // how long it takes: after a plain move, the range that clearing and
        // listing will touch is one row, however long the listing is.
        let mut s = Selection::new(1_000_000);
        s.select_only(999_999);
        assert_eq!(s.span_range(), 999_999..1_000_000);
        s.move_lead(-23, false, 1_000_000);
        assert_eq!(s.span_range(), 999_976..999_977);
        assert_eq!(s.iter().collect::<Vec<_>>(), vec![999_976]);

        // A shift-range touches its own extent and nothing more.
        s.move_lead(-10, true, 1_000_000);
        assert_eq!(s.span_range(), 999_966..999_977);
        assert_eq!(s.count(), 11);

        // Deselecting the last selected row forgets the range altogether.
        s.select_only(5);
        s.toggle(5);
        assert_eq!(s.span_range(), 0..0);
        assert_eq!(s.iter().count(), 0);
    }

    #[test]
    fn equality_is_about_what_is_selected_not_about_how_it_got_there() {
        // Row 30 was selected and deselected again: row 3 is all that is
        // selected, but the hint still reaches as far as row 30.
        let mut wandered = Selection::new(40);
        wandered.select_only(3);
        wandered.toggle(30);
        wandered.toggle(30);
        assert_eq!(wandered.span, Some((3, 30)));

        // Carrying it through a re-sort that changes nothing rebuilds it row by
        // row, which leaves a tight hint. Same rows, same anchor, same lead: the
        // same selection, and it must compare equal.
        let unchanged: Vec<u32> = (0..40).collect();
        let carried = wandered.remapped(&unchanged, &unchanged, 40);
        assert_eq!(carried.span, Some((3, 3)), "the hints differ, which is the point of the test");
        assert_eq!(wandered, carried);

        // It is still a real comparison: the same row with the lead elsewhere is
        // a different selection.
        let mut plain = Selection::new(40);
        plain.select_only(3);
        assert_eq!(selected_the_slow_way(&plain), selected_the_slow_way(&wandered));
        assert_ne!(wandered, plain);
    }

    #[test]
    fn out_of_range_indices_are_ignored_not_panicked() {
        let mut s = Selection::new(3);
        s.select_only(99);
        assert_eq!(s.count(), 0);
        s.toggle(99);
        s.extend_to(99);
        assert_eq!(s.count(), 0);
        assert!(!s.contains(99));
    }
}
