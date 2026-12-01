//! Selection: the part of a file manager that has to be *exactly* right.
//!
//! Multi-select is where file managers quietly differ and where users lose work:
//! shift-click extending from the wrong anchor, an invert that skips rows, a
//! select-all that keeps a stale anchor after the listing changed. All of it is
//! pure arithmetic over indices, which means it can be tested properly — so it is
//! kept out of the paint code on purpose.
//!
//! Storage is a `Vec<bool>` rather than a set: membership is the hot question
//! (`contains` runs for every visible row on every frame), and a bitset answers it
//! in one load. The cost is resizing when the listing changes, which happens on
//! rebuild, not on paint.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    bits: Vec<bool>,
    count: usize,
    /// Where a shift-click range starts.
    anchor: Option<usize>,
    /// The row the keyboard drives; also the last one clicked.
    lead: Option<usize>,
}

impl Selection {
    pub fn new(len: usize) -> Selection {
        Selection { bits: vec![false; len], count: 0, anchor: None, lead: None }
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

    /// Selected indices, ascending — the order an operation acts in.
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.bits.iter().enumerate().filter(|(_, &b)| b).map(|(i, _)| i)
    }

    fn set(&mut self, i: usize, on: bool) {
        if i >= self.bits.len() || self.bits[i] == on {
            return;
        }
        self.bits[i] = on;
        self.count = if on { self.count + 1 } else { self.count - 1 };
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
        self.bits.iter_mut().for_each(|b| *b = false);
        self.count = 0;
        self.anchor = None;
        self.lead = None;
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
        self.clear_count();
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
        self.bits.iter_mut().for_each(|b| *b = true);
        self.count = self.bits.len();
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
    }

    fn clear_count(&mut self) {
        self.bits.iter_mut().for_each(|b| *b = false);
        self.count = 0;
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
