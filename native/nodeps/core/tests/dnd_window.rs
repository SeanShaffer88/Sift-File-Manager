//! Drag and drop, driven the way a window drives it: presses, moves and
//! releases against the frame the user was looking at.
//!
//! The state machine's own tests (`dnd.rs`) begin drags with paths. These
//! begin them with a pointer going down on a row, so the whole seam is
//! exercised: the press that becomes a drag, the hover that finds targets in
//! the real hit map, the release that hands a plan to the operation engine,
//! and every way a drag ends without a drop.

mod support;

use sift_core::geom::Point;
use sift_core::input::{InputEvent, Mods, PointerButton};
use sift_core::ops::{Request, TransferKind};
use sift_core::scene::Hit;
use sift_core::state::Effect;
use support::{Harness, sample_fs};

fn down(h: &mut Harness, pos: Point, mods: Mods) {
    h.accept_input(InputEvent::PointerMove { pos });
    h.accept_input(InputEvent::PointerDown { pos, button: PointerButton::Primary, mods });
}

fn move_to(h: &mut Harness, pos: Point) {
    h.accept_input(InputEvent::PointerMove { pos });
}

fn release(h: &mut Harness, pos: Point) {
    h.accept_input(InputEvent::PointerUp { pos, button: PointerButton::Primary });
}

fn row_point(h: &Harness, name: &str) -> (usize, Point) {
    let i = h.names().iter().position(|n| n == name).unwrap_or_else(|| panic!("{name} is not listed"));
    let r = h.hits.rect_of(Hit::Row(i)).unwrap_or_else(|| panic!("{name} is not on screen"));
    (i, Point::new(r.center_x(), r.center_y()))
}

fn file_ops(h: &Harness) -> Vec<Request> {
    h.outbox
        .iter()
        .filter_map(|e| match e {
            Effect::FileOp { request, .. } => Some(request.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_press_that_moves_becomes_a_drag_of_the_selection_and_drops_as_a_move() {
    let mut h = Harness::start(sample_fs(), "/w");
    let (_, start) = row_point(&h, "Docs");
    let (src_i, over) = row_point(&h, "src");

    down(&mut h, start, Mods::NONE);
    assert!(!h.app.drag().is_dragging(), "the press alone is not a drag yet");
    move_to(&mut h, over);
    assert!(h.app.drag().is_dragging(), "moving past the threshold begins the drag");
    assert_eq!(h.app.drop_row(), Some(src_i), "the folder under the pointer is the target");

    let texts = h.frame();
    assert!(texts.iter().any(|t| t == "1 item"), "the badge names what is carried");

    release(&mut h, over);
    assert!(!h.app.drag().is_dragging(), "the release ends the drag");
    assert_eq!(h.app.drop_row(), None);
    assert_eq!(
        file_ops(&h),
        vec![Request::Transfer {
            kind: TransferKind::Move,
            sources: vec!["/w/Docs".into()],
            dest: "/w/src".into(),
        }],
        "the drop goes to the same executor a paste goes through"
    );
}

#[test]
fn ctrl_held_mid_drag_makes_the_drop_a_copy() {
    let mut h = Harness::start(sample_fs(), "/w");
    let (_, start) = row_point(&h, "b.txt");
    let (_, over) = row_point(&h, "Docs");

    down(&mut h, start, Mods::NONE);
    move_to(&mut h, over);
    h.accept_input(InputEvent::Modifiers { mods: Mods::CTRL });
    release(&mut h, over);
    assert_eq!(
        file_ops(&h),
        vec![Request::Transfer {
            kind: TransferKind::Copy,
            sources: vec!["/w/b.txt".into()],
            dest: "/w/Docs".into(),
        }],
        "Ctrl, pressed while the pointer is down, copies"
    );
}

#[test]
fn ctrl_held_from_the_press_makes_the_drop_a_copy() {
    let mut h = Harness::start(sample_fs(), "/w");
    let (_, start) = row_point(&h, "b.txt");
    let (_, over) = row_point(&h, "Docs");

    down(&mut h, start, Mods::CTRL);
    move_to(&mut h, over);
    release(&mut h, over);
    assert_eq!(
        file_ops(&h),
        vec![Request::Transfer {
            kind: TransferKind::Copy,
            sources: vec!["/w/b.txt".into()],
            dest: "/w/Docs".into(),
        }]
    );
}

#[test]
fn a_drop_on_the_row_it_started_from_offers_nothing() {
    let mut h = Harness::start(sample_fs(), "/w");
    let (_, start) = row_point(&h, "Docs");
    // Far enough to begin a drag, small enough to stay on the row.
    let over = Point::new(start.x + 6.0, start.y + 6.0);

    down(&mut h, start, Mods::NONE);
    move_to(&mut h, over);
    assert!(h.app.drag().is_dragging());
    assert_eq!(h.app.drop_row(), None, "a move into the folder it is already in is not offered");
    release(&mut h, over);
    assert!(file_ops(&h).is_empty(), "nothing is offered, so nothing is asked for");
}

#[test]
fn escape_cancels_a_drag_without_dropping() {
    let mut h = Harness::start(sample_fs(), "/w");
    let (_, start) = row_point(&h, "Docs");
    let (_, over) = row_point(&h, "src");

    down(&mut h, start, Mods::NONE);
    move_to(&mut h, over);
    h.key(Mods::NONE, sift_core::input::Key::Escape);
    assert!(!h.app.drag().is_dragging(), "Escape ends the drag");
    assert!(file_ops(&h).is_empty(), "a cancelled drag asks for nothing");
}

#[test]
fn a_press_that_stays_put_is_just_a_click() {
    let mut h = Harness::start(sample_fs(), "/w");
    let (_, start) = row_point(&h, "Docs");

    down(&mut h, start, Mods::NONE);
    release(&mut h, start);
    assert!(!h.app.drag().is_dragging());
    assert!(file_ops(&h).is_empty());
    assert_eq!(h.names().iter().filter(|n| n.as_str() == "Docs").count(), 1);
    let selected: Vec<String> = (0..h.names().len()).filter(|&i| h.app.selection().contains(i)).map(|_| String::from("sel")).collect();
    assert_eq!(selected.len(), 1, "the click selected the row");
}

#[test]
fn losing_the_pointer_ends_the_drag() {
    let mut h = Harness::start(sample_fs(), "/w");
    let (_, start) = row_point(&h, "Docs");
    let (_, over) = row_point(&h, "src");

    down(&mut h, start, Mods::NONE);
    move_to(&mut h, over);
    h.accept_input(InputEvent::PointerLeave);
    assert!(!h.app.drag().is_dragging(), "a drag whose release went elsewhere does not linger");
    assert!(file_ops(&h).is_empty());
}

#[test]
fn a_new_press_supersedes_a_drag_whose_release_was_lost() {
    let mut h = Harness::start(sample_fs(), "/w");
    let (_, start) = row_point(&h, "Docs");
    let (_, over) = row_point(&h, "src");

    down(&mut h, start, Mods::NONE);
    move_to(&mut h, over);
    down(&mut h, over, Mods::NONE);
    assert!(!h.app.drag().is_dragging(), "the second press ended the first drag");
    release(&mut h, over);
    assert!(file_ops(&h).is_empty(), "the superseding press is a press, not a drop");
}

// Helpers the tests above share.

#[test]
fn hovering_over_a_file_or_nowhere_offers_nothing() {
    let mut h = Harness::start(sample_fs(), "/w");
    let (_, start) = row_point(&h, "Docs");
    let (_, file_row) = row_point(&h, "b.txt");

    down(&mut h, start, Mods::NONE);

    move_to(&mut h, Point::new(start.x, start.y - 200.0));
    assert_eq!(h.app.drop_row(), None, "nowhere in particular is not a target");

    move_to(&mut h, file_row);
    assert_eq!(h.app.drop_row(), None, "a file is not a folder to drop into");

    release(&mut h, file_row);
    assert!(file_ops(&h).is_empty());
}
