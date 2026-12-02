//! Drag-and-drop, as a state machine over paths.
//!
//! **The window does not use this.** It arrived in 1.5.0 as the core half of
//! dragging, to be wired to the window later. The dragging the window has
//! had since 1.6.0 was written at the same time and apart from it, and lives
//! in [`crate::state`] (`Mode::Drag`). The two differ: here a drop is a move
//! unless Ctrl is held, and there it is a copy onto another drive, as in
//! Explorer. Nothing calls this module but its own tests, and ROADMAP.md has
//! what is to be done about that.
//!
//! A drag is data: the paths being carried, where it began, and what it is
//! hovering over. Nothing here touches a disk — whether a target folder
//! exists, or what is already in it, is a question for whoever carries the
//! resulting plan out. What is decided here is the part that can be decided
//! from the paths alone:
//!
//! * what a drop on the hovered target would do ([`DragState::effect`]),
//! * and the plan for doing it ([`DragState::plan_drop`]), expressed in the
//!   operations of [`crate::ops`] so a drop is carried out by the same
//!   executor, with the same rules, as a paste.
//!
//! The rules, matching `ops`:
//!
//! * The default drop is a **move**. Holding the copy modifier (Ctrl, the
//!   modifier of the Copy command) makes it a **copy**.
//! * Dropping something onto itself, or into a folder inside itself, is
//!   never allowed: the destination is inside the thing being moved.
//! * A move into the folder the items are already in does nothing, so it
//!   is not offered. A copy into that folder is allowed: `ops` names the
//!   arrivals beside the originals, as it does for a paste in place.
//! * With several sources from several folders, a move skips the ones
//!   already in the target folder and moves the rest; the drop is only
//!   invalid when nothing at all would happen.

use crate::geom::Point;
use crate::input::Mods;
use crate::ops::{Request, TransferKind};
use std::fmt;
use std::path::{Path, PathBuf};

/// Where a drag began: the row it started on, if it started on one, and
/// where the pointer was. A renderer draws the drag image from this; the
/// state machine only keeps it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DragOrigin {
    /// Display position of the row the drag started on.
    pub row: Option<usize>,
    /// Where the pointer went down, in logical pixels.
    pub point: Point,
}

impl DragOrigin {
    pub const fn at(point: Point) -> DragOrigin {
        DragOrigin { row: None, point }
    }

    pub const fn row(row: usize, point: Point) -> DragOrigin {
        DragOrigin { row: Some(row), point }
    }
}

/// A place a drag can be dropped. Every kind names the folder the items
/// would land in; the kinds differ only in where the user is pointing, so
/// that a renderer can highlight the right thing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropTarget {
    /// A folder's row in the list: drop into that folder.
    FolderRow(PathBuf),
    /// A place in the sidebar: drop into that folder.
    SidebarPlace(PathBuf),
    /// One step of the address bar: drop into that ancestor.
    BreadcrumbStep(PathBuf),
}

impl DropTarget {
    /// The folder a drop here would put the items into.
    pub fn path(&self) -> &Path {
        match self {
            DropTarget::FolderRow(p) | DropTarget::SidebarPlace(p) | DropTarget::BreadcrumbStep(p) => p,
        }
    }
}

/// What releasing the drag over the current target would do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropEffect {
    Copy,
    Move,
    /// No drop here: there is no target, or the drop would do nothing, or
    /// it is not allowed. A renderer shows the no-drop cursor for this.
    None,
}

impl DropEffect {
    fn of(copy: bool) -> DropEffect {
        if copy {
            DropEffect::Copy
        } else {
            DropEffect::Move
        }
    }

    fn kind(self) -> Option<TransferKind> {
        match self {
            DropEffect::Copy => Some(TransferKind::Copy),
            DropEffect::Move => Some(TransferKind::Move),
            DropEffect::None => None,
        }
    }
}

/// One item of a [`DropPlan`]: put `from` at `to`. `to` is the path the
/// item is expected to arrive at — the target folder joined with its name.
/// If that name is taken when the plan is carried out, `ops` gives the
/// arrival another one rather than replacing anything, as with a paste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropOperation {
    Copy { from: PathBuf, to: PathBuf },
    Move { from: PathBuf, to: PathBuf },
}

impl DropOperation {
    pub fn from(&self) -> &Path {
        match self {
            DropOperation::Copy { from, .. } | DropOperation::Move { from, .. } => from,
        }
    }

    pub fn to(&self) -> &Path {
        match self {
            DropOperation::Copy { to, .. } | DropOperation::Move { to, .. } => to,
        }
    }

    pub fn kind(&self) -> TransferKind {
        match self {
            DropOperation::Copy { .. } => TransferKind::Copy,
            DropOperation::Move { .. } => TransferKind::Move,
        }
    }
}

/// A drop, decided: what would happen, item by item, if the drag were
/// released now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropPlan {
    pub effect: DropEffect,
    /// The folder every operation lands in.
    pub dest: PathBuf,
    pub operations: Vec<DropOperation>,
}

impl DropPlan {
    /// The plan as the file operation that carries it out: one transfer of
    /// every source into `dest`, of the plan's kind. Every operation in a
    /// plan shares a kind and a destination folder, so this is always
    /// `Some` for a plan [`DragState::plan_drop`] made; it is an `Option`
    /// only because a plan assembled by hand might not be so uniform.
    pub fn request(&self) -> Option<Request> {
        let kind = self.effect.kind()?;
        if self.operations.iter().any(|op| op.kind() != kind || op.to().parent() != Some(self.dest.as_path())) {
            return None;
        }
        let sources = self.operations.iter().map(|op| op.from().to_path_buf()).collect();
        Some(Request::Transfer { kind, sources, dest: self.dest.clone() })
    }
}

/// Why a drop cannot be planned from the state the drag is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DndError {
    /// There is no drag in progress.
    NotDragging,
    /// The drag is not hovering over anything.
    NoTarget,
    /// The target is a dragged item itself, or a folder inside one.
    IntoItself { source: PathBuf, dest: PathBuf },
    /// A move whose items are all already in the target folder.
    AlreadyThere { dest: PathBuf },
    /// A source with no name of its own — a root — cannot be dragged.
    InvalidSource { source: PathBuf },
}

impl fmt::Display for DndError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DndError::NotDragging => write!(f, "there is no drag in progress"),
            DndError::NoTarget => write!(f, "the drag is not over a folder"),
            DndError::IntoItself { source, dest } => {
                write!(f, "{}: the destination {} is inside it", source.display(), dest.display())
            }
            DndError::AlreadyThere { dest } => write!(f, "already in {}", dest.display()),
            DndError::InvalidSource { source } => write!(f, "{} has no name to drag by", source.display()),
        }
    }
}

impl std::error::Error for DndError {}

/// A drag in progress, or none.
///
/// The transitions are the whole machine:
///
/// ```text
///   Idle ──begin_drag (with sources)──▶ Dragging ──cancel()──────────▶ Idle
///                                          │
///                                          ├──update_hover()──▶ Dragging
///                                          ├──update_modifiers()──▶ Dragging
///                                          └──drop_completed()──────▶ Idle
/// ```
///
/// [`DragState::plan_drop`] does not change the state: asking what a drop
/// would do, and doing it, are separate, so a renderer may ask every frame
/// and the answer is the one the release will act on.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum DragState {
    #[default]
    Idle,
    Dragging {
        /// What is being carried, in the order it was picked up, with any
        /// path named twice carried once.
        sources: Vec<PathBuf>,
        started_at: DragOrigin,
        current_target: Option<DropTarget>,
        /// The modifiers as last reported, from the start of the drag or
        /// from [`DragState::update_modifiers`]. Only Ctrl is read: it is
        /// what turns a move into a copy.
        mods: Mods,
    },
}

impl DragState {
    /// Start a drag of `sources` from `started_at`, with `mods` held.
    ///
    /// With no sources there is nothing to drag, and the state is left as
    /// it was — from rest, it stays idle. Beginning a drag while one is
    /// already in progress replaces it: a second pointer going down means
    /// the first drag's release was never seen.
    pub fn begin_drag(&mut self, sources: Vec<PathBuf>, started_at: DragOrigin, mods: Mods) {
        if sources.is_empty() {
            return;
        }
        let mut sources = sources;
        let mut seen = std::collections::HashSet::new();
        sources.retain(|p| seen.insert(p.clone()));
        *self = DragState::Dragging { sources, started_at, current_target: None, mods };
    }

    /// Point the drag at `target` — or at nothing, when the pointer is not
    /// over anywhere a drop could land — and say what a drop there would do.
    pub fn update_hover(&mut self, target: Option<DropTarget>) -> DropEffect {
        if let DragState::Dragging { current_target, .. } = self {
            *current_target = target;
        }
        self.effect()
    }

    /// The modifiers changed mid-drag — Ctrl pressed or released while
    /// holding the button — and say what a drop would now do.
    pub fn update_modifiers(&mut self, mods: Mods) -> DropEffect {
        if let DragState::Dragging { mods: held, .. } = self {
            *held = mods;
        }
        self.effect()
    }

    /// Abandon the drag: nothing is dropped, and the state is at rest.
    pub fn cancel(&mut self) {
        *self = DragState::Idle;
    }

    /// The drag was released and its plan handed off: the state is at rest.
    /// Whether the operation then succeeds is the operation's business,
    /// reported like any other; the drag itself is over either way.
    pub fn drop_completed(&mut self) {
        *self = DragState::Idle;
    }

    pub fn is_dragging(&self) -> bool {
        matches!(self, DragState::Dragging { .. })
    }

    /// What is being carried; empty when there is no drag.
    pub fn sources(&self) -> &[PathBuf] {
        match self {
            DragState::Dragging { sources, .. } => sources,
            DragState::Idle => &[],
        }
    }

    /// What the drag is hovering over, if anything.
    pub fn current_target(&self) -> Option<&DropTarget> {
        match self {
            DragState::Dragging { current_target, .. } => current_target.as_ref(),
            DragState::Idle => None,
        }
    }

    /// What releasing the drag now would do.
    pub fn effect(&self) -> DropEffect {
        let DragState::Dragging { sources, current_target, mods, .. } = self else {
            return DropEffect::None;
        };
        let Some(target) = current_target else {
            return DropEffect::None;
        };
        match operations(sources, target.path(), mods.ctrl) {
            Ok(ops) if !ops.is_empty() => DropEffect::of(mods.ctrl),
            _ => DropEffect::None,
        }
    }

    /// The drop the drag would make if released now.
    ///
    /// Fails, rather than planning nothing, when there is no drop to make:
    /// no drag, no target, a target inside what is being dragged, or a move
    /// of items that are all already where they would land.
    pub fn plan_drop(&self) -> Result<DropPlan, DndError> {
        let DragState::Dragging { sources, current_target, mods, .. } = self else {
            return Err(DndError::NotDragging);
        };
        let Some(target) = current_target else {
            return Err(DndError::NoTarget);
        };
        let dest = target.path().to_path_buf();
        let operations = operations(sources, &dest, mods.ctrl)?;
        Ok(DropPlan { effect: DropEffect::of(mods.ctrl), dest, operations })
    }
}

/// The operations a drop of `sources` into `dest` would perform, or why it
/// would perform none. Pure path arithmetic: `Path::starts_with` compares
/// whole components, so `/w/Docs2` is not inside `/w/Docs`.
fn operations(sources: &[PathBuf], dest: &Path, copy: bool) -> Result<Vec<DropOperation>, DndError> {
    let mut out = Vec::new();
    for from in sources {
        // A root has no file name, so there is no name to land it under.
        let Some(name) = from.file_name() else {
            return Err(DndError::InvalidSource { source: from.clone() });
        };
        if dest == from || dest.starts_with(from) {
            return Err(DndError::IntoItself { source: from.clone(), dest: dest.to_path_buf() });
        }
        if !copy && from.parent() == Some(dest) {
            // Already there: a move of this one is a no-op, so it is left
            // out. A copy is not — it arrives beside the original.
            continue;
        }
        let to = dest.join(name);
        out.push(if copy {
            DropOperation::Copy { from: from.clone(), to }
        } else {
            DropOperation::Move { from: from.clone(), to }
        });
    }
    if out.is_empty() {
        return Err(DndError::AlreadyThere { dest: dest.to_path_buf() });
    }
    Ok(out)
}
