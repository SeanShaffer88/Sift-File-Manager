//! Drag-and-drop, as a state machine over paths.
//!
//! The core never touches a disk, so neither do these: a drag is begun with
//! paths, hovered over targets named by paths, and the plan it produces is
//! compared, path for path, with the drop it should describe. Whether the
//! folders exist is not the state machine's business.

use sift_core::dnd::{DndError, DragOrigin, DragState, DropEffect, DropOperation, DropTarget};
use sift_core::geom::Point;
use sift_core::input::Mods;
use sift_core::ops::{Request, TransferKind};
use std::path::PathBuf;

fn p(s: &str) -> PathBuf {
    PathBuf::from(s)
}

fn origin() -> DragOrigin {
    DragOrigin::row(2, Point::new(40.0, 90.0))
}

/// A drag of `sources`, begun with `mods` held.
fn dragging(sources: &[&str], mods: Mods) -> DragState {
    let mut drag = DragState::Idle;
    drag.begin_drag(sources.iter().map(|s| p(s)).collect(), origin(), mods);
    drag
}

#[test]
fn beginning_a_drag_with_no_sources_stays_idle() {
    let mut drag = DragState::Idle;
    drag.begin_drag(Vec::new(), origin(), Mods::NONE);
    assert_eq!(drag, DragState::Idle);
    assert!(!drag.is_dragging());
    assert!(drag.sources().is_empty());
    assert_eq!(drag.effect(), DropEffect::None);
    assert_eq!(drag.plan_drop(), Err(DndError::NotDragging));
}

#[test]
fn hovering_the_folder_the_items_are_already_in_offers_no_move() {
    let mut drag = dragging(&["/w/Docs/guide.md", "/w/Docs/spec.pdf"], Mods::NONE);
    let effect = drag.update_hover(Some(DropTarget::FolderRow(p("/w/Docs"))));
    assert_eq!(effect, DropEffect::None);
    assert_eq!(drag.effect(), DropEffect::None);
    assert_eq!(drag.plan_drop(), Err(DndError::AlreadyThere { dest: p("/w/Docs") }));
}

#[test]
fn hovering_a_folder_inside_a_dragged_folder_offers_nothing() {
    let mut drag = dragging(&["/w/Docs"], Mods::NONE);
    // A descendant, two levels down as well as one.
    for target in ["/w/Docs/empty", "/w/Docs/empty/deeper"] {
        let effect = drag.update_hover(Some(DropTarget::FolderRow(p(target))));
        assert_eq!(effect, DropEffect::None, "{target}");
        assert_eq!(
            drag.plan_drop(),
            Err(DndError::IntoItself { source: p("/w/Docs"), dest: p(target) }),
            "{target}"
        );
    }
    // Even as a copy: the destination would be inside what is being copied.
    drag.update_modifiers(Mods::CTRL);
    assert_eq!(drag.update_hover(Some(DropTarget::FolderRow(p("/w/Docs/empty")))), DropEffect::None);
    // A folder that merely shares a prefix of the name is not a descendant:
    // path components, not text, decide.
    assert_eq!(drag.update_hover(Some(DropTarget::FolderRow(p("/w/Docs2")))), DropEffect::Copy);
}

#[test]
fn dropping_a_folder_onto_itself_is_rejected() {
    let mut drag = dragging(&["/w/Docs"], Mods::NONE);
    let effect = drag.update_hover(Some(DropTarget::FolderRow(p("/w/Docs"))));
    assert_eq!(effect, DropEffect::None);
    assert_eq!(drag.plan_drop(), Err(DndError::IntoItself { source: p("/w/Docs"), dest: p("/w/Docs") }));
}

#[test]
fn hovering_another_folder_plans_a_move_with_the_right_targets() {
    let mut drag = dragging(&["/x/one.txt", "/x/two"], Mods::NONE);
    let effect = drag.update_hover(Some(DropTarget::FolderRow(p("/w"))));
    assert_eq!(effect, DropEffect::Move);

    let plan = drag.plan_drop().expect("a plan");
    assert_eq!(plan.effect, DropEffect::Move);
    assert_eq!(plan.dest, p("/w"));
    assert_eq!(
        plan.operations,
        vec![
            DropOperation::Move { from: p("/x/one.txt"), to: p("/w/one.txt") },
            DropOperation::Move { from: p("/x/two"), to: p("/w/two") },
        ]
    );
    // And the plan is the transfer the executor already knows how to run.
    assert_eq!(
        plan.request(),
        Some(Request::Transfer {
            kind: TransferKind::Move,
            sources: vec![p("/x/one.txt"), p("/x/two")],
            dest: p("/w"),
        })
    );
    // Planning changed nothing: the drag is still in progress, over `/w`.
    assert!(drag.is_dragging());
    assert_eq!(drag.current_target(), Some(&DropTarget::FolderRow(p("/w"))));
}

#[test]
fn a_move_skips_what_is_already_there_and_moves_the_rest() {
    let mut drag = dragging(&["/w/local.txt", "/x/arriving.txt"], Mods::NONE);
    assert_eq!(drag.update_hover(Some(DropTarget::FolderRow(p("/w")))), DropEffect::Move);
    let plan = drag.plan_drop().expect("a plan");
    assert_eq!(
        plan.operations,
        vec![DropOperation::Move { from: p("/x/arriving.txt"), to: p("/w/arriving.txt") }]
    );
    assert_eq!(
        plan.request(),
        Some(Request::Transfer { kind: TransferKind::Move, sources: vec![p("/x/arriving.txt")], dest: p("/w") })
    );
}

#[test]
fn the_copy_modifier_plans_a_copy() {
    // Held from the start of the drag.
    let mut drag = dragging(&["/x/one.txt"], Mods::CTRL);
    assert_eq!(drag.update_hover(Some(DropTarget::FolderRow(p("/w")))), DropEffect::Copy);
    let plan = drag.plan_drop().expect("a plan");
    assert_eq!(plan.operations, vec![DropOperation::Copy { from: p("/x/one.txt"), to: p("/w/one.txt") }]);
    assert_eq!(
        plan.request(),
        Some(Request::Transfer { kind: TransferKind::Copy, sources: vec![p("/x/one.txt")], dest: p("/w") })
    );

    // Or pressed mid-drag, and released again: the effect follows it.
    let mut drag = dragging(&["/x/one.txt"], Mods::NONE);
    assert_eq!(drag.update_hover(Some(DropTarget::FolderRow(p("/w")))), DropEffect::Move);
    assert_eq!(drag.update_modifiers(Mods::CTRL), DropEffect::Copy);
    assert_eq!(drag.plan_drop().map(|plan| plan.effect), Ok(DropEffect::Copy));
    assert_eq!(drag.update_modifiers(Mods::NONE), DropEffect::Move);
}

#[test]
fn a_copy_into_the_folder_the_items_are_in_is_allowed() {
    // A move there would do nothing, but a copy arrives beside the
    // original, named by the same rules as a paste in place.
    let mut drag = dragging(&["/w/b.txt"], Mods::CTRL);
    assert_eq!(drag.update_hover(Some(DropTarget::FolderRow(p("/w")))), DropEffect::Copy);
    let plan = drag.plan_drop().expect("a plan");
    assert_eq!(plan.operations, vec![DropOperation::Copy { from: p("/w/b.txt"), to: p("/w/b.txt") }]);
}

#[test]
fn sidebar_places_and_breadcrumb_steps_resolve_as_targets() {
    let mut drag = dragging(&["/x/one.txt"], Mods::NONE);
    assert_eq!(drag.update_hover(Some(DropTarget::SidebarPlace(p("/w/Docs")))), DropEffect::Move);
    let plan = drag.plan_drop().expect("a plan");
    assert_eq!(plan.dest, p("/w/Docs"));
    assert_eq!(plan.operations, vec![DropOperation::Move { from: p("/x/one.txt"), to: p("/w/Docs/one.txt") }]);

    assert_eq!(drag.update_hover(Some(DropTarget::BreadcrumbStep(p("/")))), DropEffect::Move);
    let plan = drag.plan_drop().expect("a plan");
    assert_eq!(plan.dest, p("/"));
    assert_eq!(plan.operations, vec![DropOperation::Move { from: p("/x/one.txt"), to: p("/one.txt") }]);

    // The kinds are kept apart, so a renderer can highlight the right one.
    assert_eq!(drag.current_target(), Some(&DropTarget::BreadcrumbStep(p("/"))));
}

#[test]
fn hovering_nothing_plans_nothing() {
    let mut drag = dragging(&["/x/one.txt"], Mods::NONE);
    assert_eq!(drag.effect(), DropEffect::None, "nothing hovered yet");
    assert_eq!(drag.plan_drop(), Err(DndError::NoTarget));
    drag.update_hover(Some(DropTarget::FolderRow(p("/w"))));
    assert_eq!(drag.update_hover(None), DropEffect::None);
    assert_eq!(drag.plan_drop(), Err(DndError::NoTarget));
}

#[test]
fn cancel_returns_the_drag_to_rest() {
    let mut drag = dragging(&["/x/one.txt"], Mods::NONE);
    drag.update_hover(Some(DropTarget::FolderRow(p("/w"))));
    drag.cancel();
    assert_eq!(drag, DragState::Idle);
    assert_eq!(drag.effect(), DropEffect::None);
    assert_eq!(drag.plan_drop(), Err(DndError::NotDragging));
    // Cancelling at rest is nothing, and does nothing.
    drag.cancel();
    assert_eq!(drag, DragState::Idle);
}

#[test]
fn a_completed_drop_returns_the_drag_to_rest() {
    let mut drag = dragging(&["/x/one.txt"], Mods::NONE);
    drag.update_hover(Some(DropTarget::FolderRow(p("/w"))));
    assert!(drag.plan_drop().is_ok());
    drag.drop_completed();
    assert_eq!(drag, DragState::Idle);
    assert!(drag.sources().is_empty());
    assert_eq!(drag.current_target(), None);
}

#[test]
fn a_source_named_twice_is_carried_once() {
    let drag = dragging(&["/x/one.txt", "/x/one.txt", "/x/two"], Mods::NONE);
    assert_eq!(drag.sources(), &[p("/x/one.txt"), p("/x/two")]);
    // Where the drag began is kept as it was given.
    match &drag {
        DragState::Dragging { started_at, .. } => assert_eq!(*started_at, origin()),
        other => panic!("not dragging: {other:?}"),
    }
}
