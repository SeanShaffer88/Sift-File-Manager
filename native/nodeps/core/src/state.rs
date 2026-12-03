//! The application state, and the one function that changes it.
//!
//! [`App`] is everything the window shows. It changes in exactly three ways —
//! [`App::input`] (the user did something), [`App::run`] (a command, by name) and
//! [`App::event`] (work finished elsewhere) — and each of those returns a list of
//! [`Effect`]s instead of performing them. Reading a directory, asking the shell to
//! open a file, touching the clipboard: the core only *describes* these. Something
//! outside carries them out on a worker and reports back with an [`Event`].
//!
//! Three consequences worth the indirection:
//!
//! 1. The UI thread cannot block on a disk, because nothing reachable from here can
//!    read one.
//! 2. The paint code cannot change state, because it is handed `&App`.
//! 3. Everything is testable as plain function calls: press a key, perform the
//!    effects against an in-memory file system, look at the result.

use crate::command::{self, Command, Motion};
use crate::diag::Log;
use crate::entry::Entry;
use crate::geom::{Color, Point};
use crate::input::{Chord, InputEvent, Key, Mods, PointerButton};
use crate::layout::{Metrics, ROW_H};
use crate::meta::Metadata;
use crate::ops::{self, NameRules, OpError, Outcome, Progress, Request, TransferKind};
use crate::paths;
use crate::ports::{
    ClipboardError, ClipboardFiles, ScanError, ShellError, ShellVerb, TrashError, Trashed, WatchError,
};
use crate::scene::{Hit, HitMap};
use crate::selection::Selection;
use crate::textfield::TextField;
use crate::view::{format_size, matches_filter, prefix_matches, Listed, ListingData, Model, Sort};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Listings up to this many entries are re-sorted and re-filtered on the calling
/// thread; larger ones go to a worker and the old order stays on screen until the
/// new one arrives. Measured cost at the limit is well under a millisecond-scale
/// frame; `sift-bench` prints the real figures.
pub const INLINE_ORDER_LIMIT: usize = 5_000;

const DOUBLE_CLICK_MS: i64 = 500;
const DOUBLE_CLICK_SLOP: f32 = 4.0;
const TYPEAHEAD_RESET_MS: i64 = 1_000;
const STATUS_TTL_MS: i64 = 6_000;
const ERROR_TTL_MS: i64 = 12_000;
/// How long the caret stays on, and then off.
pub const CARET_BLINK_MS: i64 = 530;

/// How long a status message stays up. Errors stay longer: they take reading.
fn status_ttl(level: Level) -> i64 {
    if level == Level::Error {
        ERROR_TTL_MS
    } else {
        STATUS_TTL_MS
    }
}
const HISTORY_LIMIT: usize = 200;
/// A load faster than this never shows "Loading…": a flash of it is worse than
/// nothing.
pub const LOADING_NOTICE_MS: i64 = 150;

/// A named location in the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub label: String,
    pub path: PathBuf,
}

/// One segment of the address bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    pub path: PathBuf,
}

/// One line of the sidebar's tag list, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagLine {
    pub leaf: String,
    pub color: Color,
    /// How many paths carry it, already as text.
    pub count: String,
}

/// The tags in use, by leaf name: two tags that share a leaf share a line.
fn tag_lines(meta: &Metadata) -> Vec<TagLine> {
    let mut counted: Vec<(&str, Color, usize)> = Vec::new();
    for tag in meta.tags() {
        let n = meta.usage(tag.id);
        if n == 0 {
            continue;
        }
        match counted.iter_mut().find(|(leaf, _, _)| *leaf == tag.leaf()) {
            Some(slot) => slot.2 += n,
            None => counted.push((tag.leaf(), tag.color, n)),
        }
    }
    counted.sort_by(|a, b| a.0.cmp(b.0));
    counted
        .into_iter()
        .map(|(leaf, color, n)| TagLine { leaf: leaf.to_string(), color, count: n.to_string() })
        .collect()
}

/// Work the core wants done. Data only: performing one is somebody else's job.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// List `dir` and build its rows. Answered by [`Event::Loaded`].
    Load {
        generation: u64,
        dir: PathBuf,
        meta: Arc<Metadata>,
        now_ms: i64,
        sort: Sort,
        /// The filter the rows are to arrive under. Empty for a folder being
        /// gone to; the one that is on for a folder being read again.
        filter: String,
        show_hidden: bool,
    },
    /// Re-sort and re-filter a large listing. Answered by [`Event::Reordered`].
    Reorder { generation: u64, data: Arc<ListingData>, sort: Sort, filter: String, show_hidden: bool },
    /// Ask the operating system's shell to act on a path.
    Shell { verb: ShellVerb, path: PathBuf },
    CopyText(String),
    /// Fetch the clipboard's text. Answered by [`Event::Clipboard`].
    ReadClipboard,
    /// Carry out a file operation. Answered by any number of
    /// [`Event::OpProgress`] and then exactly one [`Event::OpDone`].
    FileOp { id: u64, request: Request },
    /// Ask a running file operation to stop. It still answers with
    /// [`Event::OpDone`], saying how far it got.
    StopOp { id: u64 },
    /// Move these to the Recycle Bin. Answered by [`Event::Trashed`].
    Trash { id: u64, paths: Vec<PathBuf> },
    /// Put a list of files on the clipboard, to be copied or (`cut`) moved by
    /// whoever pastes them. Answered by [`Event::FilesCopied`].
    CopyFiles { paths: Vec<PathBuf>, cut: bool },
    /// Fetch the clipboard's list of files. Answered by [`Event::ClipboardFiles`].
    ReadClipboardFiles,
    /// These files were cut and have now been moved: take them off the
    /// clipboard, if it still holds exactly them, cut. Anything put there
    /// since is left alone. Answered by [`Event::CutForgotten`].
    ForgetCut { paths: Vec<PathBuf> },
    /// Watch `dir` for changes made by anything else, in place of whatever
    /// was watched before. Changes arrive as [`Event::FolderChanged`]; if
    /// the watch cannot be made, or stops being possible, that is answered
    /// once by [`Event::WatchFailed`] and the folder is then simply not
    /// watched — it is still refreshed by hand, as before there was a watch.
    Watch { dir: PathBuf },
    Quit,
}

/// Work that finished.
#[derive(Debug, PartialEq)]
pub enum Event {
    Loaded { generation: u64, dir: PathBuf, result: Result<Box<Model>, ScanError> },
    Reordered { generation: u64, order: Vec<u32>, listed: Listed, sort: Sort, filter: String, show_hidden: bool },
    ShellDone { verb: ShellVerb, path: PathBuf, result: Result<(), ShellError> },
    Clipboard(Result<String, ClipboardError>),
    Copied(Result<(), ClipboardError>),
    OpProgress { id: u64, progress: Progress },
    OpDone { id: u64, outcome: Outcome },
    Trashed { id: u64, result: Result<Trashed, TrashError> },
    FilesCopied { count: usize, cut: bool, result: Result<(), ClipboardError> },
    ClipboardFiles(Result<ClipboardFiles, ClipboardError>),
    CutForgotten(Result<(), ClipboardError>),
    /// The folder `dir` changed on disk, changed by something that is not
    /// this application. `many` is set when the changes came too fast to be
    /// followed one by one; the answer is the same either way — the folder
    /// is read again in full — and the difference is only in what is logged.
    FolderChanged { dir: PathBuf, many: bool },
    /// Watching `dir` could not be done, or stopped being possible. The
    /// folder is not watched from here on; nothing else changes.
    WatchFailed { dir: PathBuf, error: WatchError },
    /// The window layer saying what it is drawing with, once it knows.
    Backend { label: String },
    /// Folders the system keeps track of by where they are: on Windows,
    /// Desktop, Documents, Pictures, the user's own folder and the like. The
    /// window layer names them once, when it starts. A drag does not move
    /// one, or a folder that holds one.
    KnownFolders { paths: Vec<PathBuf> },
    /// A worker failed in a way that has no more specific event — it panicked
    /// while re-ordering, or could not be started at all.
    WorkerFailed { task: &'static str, message: String },
    /// Something outside the application that the user should be told: a
    /// settings file that could not be read at start-up, for instance. Shown in
    /// the status bar and kept in the event log.
    Notice { level: Level, text: String },
}

/// Which part of the window has the keyboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// The file list.
    Browse,
    /// The address bar is being typed into.
    EditPath(TextField),
    /// The filter box is being typed into.
    Filter(TextField),
    Palette(PaletteState),
    /// A row's name is being typed over, in place.
    Rename(RenameState),
    /// A right-click menu is open. It has the keyboard until it closes.
    Menu(MenuState),
    /// Rows are being dragged with the button held. No key reaches the list
    /// until they are let go of, and only Esc does anything.
    Drag(DragState),
}

/// How far the pointer travels with the button down before a press on a row
/// is a drag and no longer a click, in either direction. Windows uses four
/// pixels.
pub const DRAG_SLOP: f32 = 4.0;

/// The least time between the button going down and coming up for what
/// happened in between to be a drag. Sooner than this it is taken for a hand
/// that slipped during a click, and nothing is moved. There is no undo, and a
/// file that has gone into the folder on the next row is not where anyone
/// would look for it.
pub const DRAG_MIN_MS: i64 = 150;

/// How near the top or the bottom of the list a drag is held for the list to
/// scroll under it: one row.
pub const DRAG_SCROLL_ZONE: f32 = ROW_H;
/// How fast it scrolls then, in pixels a millisecond: about thirteen rows a
/// second.
const DRAG_SCROLL_PER_MS: f64 = 0.35;
/// The most time one step of that scrolling stands for. After a pause the
/// list moves on from where it was; it does not jump.
const DRAG_SCROLL_MAX_STEP_MS: i64 = 50;
/// How soon the next step is wanted.
const DRAG_SCROLL_FRAME_MS: i64 = 16;

/// What a click on a row still has to do when the button comes up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AtRelease {
    Nothing,
    /// The row was one of several selected. The others stayed selected while
    /// the button was down, so that all of them could be dragged, and go now
    /// that it has come up without moving.
    SelectOnly,
    /// Ctrl was held on a selected row. It leaves the selection now, and not
    /// when the button went down, for the same reason.
    Unselect,
}

/// The primary button is down on a row and has not moved far enough to be a
/// drag.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Press {
    at: Point,
    row: usize,
    at_release: AtRelease,
    /// When the button went down.
    since_ms: i64,
}

/// Rows being dragged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DragState {
    /// What is being dragged, as paths: the rows that were selected when the
    /// pointer began to move.
    pub sources: Vec<PathBuf>,
    /// What to call them: the name when there is one, "3 items" when there
    /// are more.
    pub subject: String,
    /// When the button went down.
    pub since_ms: i64,
    /// The name of one of them that is to stay where it is, if any is: a
    /// folder the system keeps track of by its place. Those can be copied by
    /// dragging and are not moved by it. See `App::stays_put`.
    pub pinned: Option<String>,
}

/// Where a drag would put what it carries if it were let go of now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropTarget {
    pub dest: PathBuf,
    /// The folder's name as it is written where the pointer is, shortened if
    /// it is long.
    pub name: String,
    pub kind: TransferKind,
}

/// One entry of a right-click menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub command: Command,
    /// What the entry says: the command's title, except where the title alone
    /// would be taken to mean something else (see `MenuState::new`).
    pub label: String,
    /// The key that does the same thing, so that the menu teaches it.
    pub chord: String,
    /// It begins a group: a rule is drawn above it.
    pub rule_above: bool,
}

/// A right-click menu: where it was asked for, and what it offers.
///
/// Whether an entry can be chosen is not kept here. It is asked of the
/// application when the menu is drawn and again when an entry is clicked,
/// because what was so when the menu opened need not be so a moment later: a
/// copy that was running has finished, or one has begun.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuState {
    /// Where it was asked for, in whole logical pixels. The layout puts the
    /// panel there, or as near as keeps all of it inside the window.
    pub at: (i32, i32),
    pub items: Vec<MenuItem>,
    /// The entry under the pointer, or the one the arrow keys have reached.
    /// None when the menu opens: its corner is at the pointer, and nothing is
    /// chosen until the pointer or a key moves.
    pub highlight: Option<usize>,
}

/// What a right-click on a row offers, with `true` where a group begins. The
/// order is Explorer's: what opens it, what moves it, what changes it.
///
/// The last group is about the folder on screen and not about the row. It is
/// here because the empty part of the list, where the folder's own menu is,
/// is not always there. A folder with more rows than the window has room for
/// has no empty part, and then a row is all there is to right-click. The
/// first picture of this menu on a real screen was of such a folder: in it
/// New folder and Paste could not be reached with the mouse at all.
const ROW_MENU: &[(Command, bool)] = &[
    (Command::Open, false),
    (Command::OpenWith, false),
    (Command::Reveal, false),
    (Command::Cut, true),
    (Command::Copy, false),
    (Command::CopyPath, false),
    (Command::Rename, true),
    (Command::Delete, false),
    (Command::NewFolder, true),
    (Command::Paste, false),
    // Last, where Explorer has it, and about the row again.
    (Command::Properties, true),
];

/// The most of a folder's name that a menu entry shows.
const MENU_NAME_CHARS: usize = 24;

/// `name`, or its beginning and an ellipsis where it is longer than `max`
/// characters.
fn shortened(name: &str, max: usize) -> String {
    if name.chars().count() <= max {
        return name.to_string();
    }
    let mut short: String = name.chars().take(max.saturating_sub(1)).collect();
    short.truncate(short.trim_end().len());
    short.push('\u{2026}');
    short
}

/// What a right-click on the empty part of the list offers: it is about the
/// folder. Nothing was pointed at, so Paste is said plainly here. In the menu
/// of a row it names the folder (see `MenuState::new`).
const FOLDER_MENU: &[(Command, bool)] = &[
    (Command::NewFolder, false),
    (Command::Paste, false),
    (Command::Refresh, true),
    (Command::SelectAll, false),
    (Command::ToggleHidden, false),
    (Command::Reveal, true),
    (Command::CopyPath, false),
    (Command::Properties, false),
];

impl MenuState {
    /// `into` is the name of the folder on screen, given when the menu is
    /// about a row. There Paste says where it pastes: "Paste into Photos".
    /// Explorer's Paste on a folder pastes into the folder that was
    /// right-clicked, and Sift's pastes into the folder on screen, so a bare
    /// "Paste" on a row would read as the first and do the second.
    fn new(at: Point, offers: &[(Command, bool)], into: Option<&str>) -> MenuState {
        let items = offers
            .iter()
            .map(|&(command, rule_above)| MenuItem {
                command,
                label: match (command, into) {
                    (Command::Paste, Some(name)) if !name.is_empty() => {
                        format!("Paste into {}", shortened(name, MENU_NAME_CHARS))
                    }
                    _ => command.spec().title.to_string(),
                },
                chord: command.chord().map(Chord::label).unwrap_or_default(),
                rule_above,
            })
            .collect();
        // A pointer position is finite, and a menu has no use for the fraction.
        MenuState { at: (at.x.round() as i32, at.y.round() as i32), items, highlight: None }
    }
}

/// A rename in progress: the field, and which row it is over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameState {
    pub field: TextField,
    /// The name being changed, as the row shows it.
    pub name: String,
    /// Display position of the row.
    pub pos: usize,
}

/// What kind of file operation is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    NewFolder,
    Rename,
    Copy,
    Move,
    Delete,
}

impl ActivityKind {
    /// Whether there is anything a request to stop could do.
    ///
    /// A copy or a move is many steps, and can be left between two of them.
    /// Making a folder and renaming are one call to the system each, done or
    /// not done. And a delete is in the hands of the system once it is asked
    /// for. Offering to stop any of those would be offering nothing.
    pub fn can_be_stopped(self) -> bool {
        matches!(self, ActivityKind::Copy | ActivityKind::Move)
    }
}

/// The file operation that is running. There is at most one.
#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    pub id: u64,
    pub kind: ActivityKind,
    /// How many items were named when it was asked for.
    pub count: usize,
    /// What it acts on, for messages: the name when there is one, "3 items"
    /// when there are more.
    pub subject: String,
    /// The folder it was started in.
    pub dir: PathBuf,
    /// What the status bar says about it, rebuilt when progress arrives and
    /// never while painting.
    pub text: String,
    /// How much of it is done, from 0 to 1, when that can be known.
    pub fraction: Option<f32>,
    /// Whether it has been asked to stop and has not yet answered.
    pub stopping: bool,
    /// Where the first of the rows it acts on was, so that after a delete the
    /// focus can be put on whatever is there instead.
    pub at: Option<usize>,
    /// The name of the folder it puts things into, when that was chosen by
    /// dropping them on it. What is dropped leaves the screen, so the
    /// message afterwards says where it went.
    pub into: Option<String>,
}

/// What to do in the list once a folder has been read again after a file
/// operation: which names to select, and whether to start naming the first.
#[derive(Debug, Clone, Default, PartialEq)]
struct Then {
    select: Vec<String>,
    rename: bool,
    /// Failing any names, the position to put the focus at: where the first
    /// deleted row was, so the keyboard stays where the eye is.
    at: Option<usize>,
    /// Read the folder without its filter if the filter would hide these
    /// names. For what was asked for a moment ago and is about to be looked
    /// at: a new folder, a new name. Not for a copy that finishes under a
    /// filter typed since.
    reveal: bool,
    /// The message in the status bar is about the operation, not about
    /// getting here, and reading the folder again does not make it stale.
    after_operation: bool,
}

/// One line of the command palette, with its shortcut already rendered to text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteRow {
    pub command: Command,
    pub chord: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteState {
    pub field: TextField,
    pub rows: Vec<PaletteRow>,
    pub highlight: usize,
}

impl PaletteState {
    fn new() -> PaletteState {
        let mut p = PaletteState { field: TextField::new(""), rows: Vec::new(), highlight: 0 };
        p.search();
        p
    }

    fn search(&mut self) {
        self.rows = command::search(self.field.text())
            .into_iter()
            .map(|c| PaletteRow { command: c, chord: c.chord().map(Chord::label).unwrap_or_default() })
            .collect();
        self.highlight = 0;
    }
}

/// Whether a directory is being read, and how the last attempt went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Load {
    Idle,
    Loading { dir: PathBuf, since_ms: i64 },
    Failed { dir: PathBuf, error: ScanError },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

/// The transient message in the status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub level: Level,
    pub text: String,
    pub at_ms: i64,
}

/// A place in the history, with enough to put the view back as it was.
#[derive(Debug, Clone, PartialEq)]
struct Visit {
    dir: PathBuf,
    scroll: f64,
    lead: Option<String>,
}

/// What a pending load is for, which decides what happens to the history.
#[derive(Debug, Clone, PartialEq)]
enum Intent {
    Initial,
    /// Somewhere new. `focus` names an entry to select on arrival — going up
    /// selects the folder that was just left.
    Push { focus: Option<String> },
    Back(Visit),
    Forward(Visit),
    /// The same directory again.
    Reload { lead: Option<String>, scroll: f64, then: Then },
}

#[derive(Debug, Clone, PartialEq)]
struct PendingLoad {
    generation: u64,
    intent: Intent,
}

#[derive(Debug, Clone, PartialEq)]
struct PendingOrder {
    generation: u64,
    sort: Sort,
    filter: String,
    show_hidden: bool,
}

/// What to start with.
///
/// `start` and the places are paths from outside — a command line, an
/// environment variable — so they are tidied on the way in ([`paths::tidy`]).
/// They should be absolute: the core has no working directory to resolve a
/// relative one against.
#[derive(Debug, Clone)]
pub struct Config {
    pub start: PathBuf,
    pub places: Vec<Place>,
    pub meta: Metadata,
    pub now_ms: i64,
    /// Window size in logical pixels.
    pub size: (f32, f32),
}

/// Everything the window shows.
#[derive(Debug)]
pub struct App {
    pub(crate) model: Model,
    pub(crate) selection: Selection,
    pub(crate) meta: Arc<Metadata>,
    pub(crate) places: Vec<Place>,
    pub(crate) crumbs: Vec<Crumb>,
    pub(crate) mode: Mode,
    pub(crate) load: Load,
    pub(crate) status: Option<Status>,
    /// Why the last load failed, as text, and what to do about it. Kept as
    /// strings so the list area can show them without formatting each frame.
    pub(crate) failure: String,
    pub(crate) failure_hint: &'static str,
    pub(crate) tag_lines: Vec<TagLine>,
    pub(crate) log: Log,
    pub(crate) show_diag: bool,
    pub(crate) backend: String,
    /// "3 folders · 12 files · 4.1 MB", rebuilt when the listing changes.
    pub(crate) summary: String,
    /// "2 selected · 1.4 KB", rebuilt when the selection changes.
    pub(crate) selection_summary: String,
    pub(crate) scroll: f64,
    pub(crate) size: (f32, f32),
    pub(crate) pointer: Option<Point>,
    pub(crate) now_ms: i64,
    pub(crate) dragging_thumb: Option<f32>,
    /// The button is down on a row and has not yet moved.
    press: Option<Press>,
    /// The modifier keys held, as last reported.
    mods: Mods,
    /// How many files dragged from another program are over the window.
    incoming: usize,
    /// Folders the system keeps track of by where they are, as the window
    /// layer named them. See `App::stays_put`.
    fixed: Vec<PathBuf>,
    /// The file operation in progress, if there is one.
    pub(crate) activity: Option<Activity>,
    /// Counts file operations, so an answer can be matched to its question.
    op_seq: u64,
    /// The folder a paste was asked for in, while the clipboard is being read.
    paste_into: Option<PathBuf>,
    /// While files that were cut are being moved: where they were, which is
    /// what the clipboard still lists.
    cut_sources: Option<Vec<PathBuf>>,
    /// The list is out of date and is to be read again as soon as nothing
    /// else has the keyboard.
    stale: Option<Then>,
    /// The folder a watch for changes was last asked for. A listing that
    /// arrives for a different folder asks again; one that arrives for this
    /// one does not, so a watch that failed is not asked for again until
    /// somewhere else has been shown.
    watching: Option<PathBuf>,
    back: Vec<Visit>,
    forward: Vec<Visit>,
    generation: u64,
    pending_load: Option<PendingLoad>,
    order_generation: u64,
    pending_order: Option<PendingOrder>,
    typed: String,
    typed_at: i64,
    last_click: Option<(usize, i64, Point)>,
}

/// The crumb trail for a directory: one segment per ancestor, root first.
pub fn crumbs_for(dir: &Path) -> Vec<Crumb> {
    let mut out: Vec<Crumb> = dir
        .ancestors()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| Crumb {
            label: match p.file_name() {
                Some(name) => name.to_string_lossy().into_owned(),
                // A root has no file name: show it as it is written ("C:\", "/").
                None => p.to_string_lossy().into_owned(),
            },
            path: p.to_path_buf(),
        })
        .collect();
    out.reverse();
    out
}

fn is_paste(chord: Chord) -> bool {
    chord == Chord::new(Mods::CTRL, Key::Char('V'))
}

/// What a key press in a text mode turned out to mean. Computed while the field
/// is borrowed, acted on after, so the two never overlap.
enum Typed {
    Nothing,
    Run(Command),
    GoTo(String),
    FilterChanged(String),
    FocusList,
    RunFromPalette(Option<Command>),
    Paste,
    CommitRename,
}

/// What a new folder is called before it is given a name.
pub const NEW_FOLDER: &str = "New folder";

/// What is said when a second file operation is asked for while one runs.
const BUSY: &str = "Wait for the operation in progress to finish";
/// The same, when the one that is running can be stopped.
const BUSY_OR_STOP: &str = "Wait for the operation in progress to finish, or stop it";

/// "3 items", or the name when there is only one. A long name is shortened:
/// this is for a sentence in the status bar.
fn how_many(count: usize, only: Option<&str>) -> String {
    match (count, only) {
        (1, Some(name)) => paths::short_name(name),
        (1, None) => "1 item".to_string(),
        (n, _) => format!("{n} items"),
    }
}

/// The name a path ends in, exactly: what the row for it is called.
fn leaf(path: &Path) -> String {
    path.file_name().map_or_else(|| path.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}

impl App {
    /// Start in `cfg.start`. The returned effects ask for its listing; until that
    /// arrives the list is empty and says it is loading.
    pub fn new(cfg: Config) -> (App, Vec<Effect>) {
        let start = paths::tidy(&cfg.start);
        let mut app = App::blank(cfg, Model::empty(start.clone()));
        let mut fx = Vec::new();
        app.begin_load(start, Intent::Initial, &mut fx);
        (app, fx)
    }

    /// Start with a listing already in hand — a profile's, for instance — and no
    /// scan.
    pub fn with_model(cfg: Config, model: Model) -> App {
        let mut app = App::blank(cfg, model);
        app.selection = Selection::new(app.model.len());
        app.refresh_summaries();
        let n = app.model.len();
        app.log.push(app.now_ms, "loaded", format!("{} ({n} shown)", app.dir().display()));
        app
    }

    fn blank(cfg: Config, model: Model) -> App {
        let crumbs = crumbs_for(&model.data.dir);
        let mut app = App {
            selection: Selection::new(model.len()),
            model,
            tag_lines: tag_lines(&cfg.meta),
            failure: String::new(),
            failure_hint: "",
            meta: Arc::new(cfg.meta),
            // Tidied for the same reason as the start folder: a place is where a
            // click on it goes, and the sidebar marks the one that is current by
            // comparing it with where the application is.
            places: cfg.places.into_iter().map(|p| Place { path: paths::tidy(&p.path), ..p }).collect(),
            crumbs,
            mode: Mode::Browse,
            load: Load::Idle,
            status: None,
            log: Log::default(),
            show_diag: false,
            backend: String::new(),
            summary: String::new(),
            selection_summary: String::new(),
            scroll: 0.0,
            size: cfg.size,
            pointer: None,
            now_ms: cfg.now_ms,
            dragging_thumb: None,
            press: None,
            mods: Mods::NONE,
            incoming: 0,
            fixed: Vec::new(),
            activity: None,
            op_seq: 0,
            paste_into: None,
            cut_sources: None,
            stale: None,
            watching: None,
            back: Vec::new(),
            forward: Vec::new(),
            generation: 0,
            pending_load: None,
            order_generation: 0,
            pending_order: None,
            typed: String::new(),
            typed_at: 0,
            last_click: None,
        };
        app.refresh_summaries();
        app
    }

    // ---- reading ---------------------------------------------------------

    /// The directory on screen.
    pub fn dir(&self) -> &Path {
        &self.model.data.dir
    }

    pub fn model(&self) -> &Model {
        &self.model
    }

    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    pub fn mode(&self) -> &Mode {
        &self.mode
    }

    pub fn load(&self) -> &Load {
        &self.load
    }

    pub fn status(&self) -> Option<&Status> {
        self.status.as_ref()
    }

    /// The file operation in progress, if there is one.
    pub fn activity(&self) -> Option<&Activity> {
        self.activity.as_ref()
    }

    pub fn log(&self) -> &Log {
        &self.log
    }

    pub fn crumbs(&self) -> &[Crumb] {
        &self.crumbs
    }

    pub fn places(&self) -> &[Place] {
        &self.places
    }

    /// Where the pointer is, if it is over the window.
    pub fn pointer(&self) -> Option<Point> {
        self.pointer
    }

    /// The modifier keys held, as last reported.
    pub fn mods(&self) -> Mods {
        self.mods
    }

    /// How many files dragged from another program are over the window.
    pub fn incoming(&self) -> usize {
        self.incoming
    }

    /// What the window says while files from another program are held over
    /// it: what letting go of them would do.
    pub fn incoming_hint(&self) -> Option<String> {
        if self.incoming == 0 {
            return None;
        }
        if !self.has_subject(Command::Paste) {
            return Some("Nothing can be dropped here: this folder has not been read".to_string());
        }
        let here = self.crumbs.last().map_or_else(String::new, |c| shortened(&c.label, MENU_NAME_CHARS));
        Some(format!("Drop to copy {} into {here}", how_many(self.incoming, None)))
    }

    /// Where a release over `hit` would put what is being dragged, and
    /// whether as a move or as a copy. `None` when nothing is being dragged,
    /// or when it cannot go there.
    ///
    /// Somewhere to drop is a folder: a row that is one, a place in the
    /// sidebar, a step of the address bar. It is not the folder the things
    /// are already in, and it is not a folder that is being dragged, or
    /// anything inside one.
    ///
    /// With no key held it is a move within a drive and a copy onto another,
    /// as in Explorer. Ctrl makes it a copy and Shift a move, wherever to.
    pub fn drop_target(&self, hit: Option<Hit>) -> Option<DropTarget> {
        let Mode::Drag(drag) = &self.mode else {
            return None;
        };
        let (dest, name) = match hit? {
            Hit::Row(i) => {
                let entry = self.model.entry(i).filter(|e| e.is_dir())?;
                (self.dir().join(entry.os_name()), entry.name.as_str())
            }
            Hit::Place(i) => self.places.get(i).map(|p| (p.path.clone(), p.label.as_str()))?,
            Hit::Crumb(i) => self.crumbs.get(i).map(|c| (c.path.clone(), c.label.as_str()))?,
            _ => return None,
        };
        let already_there = drag.sources.iter().any(|s| s.parent() == Some(dest.as_path()));
        let into_itself = drag.sources.iter().any(|s| dest.starts_with(s));
        if already_there || into_itself {
            return None;
        }
        let one_volume = drag.sources.first().is_some_and(|s| paths::same_volume(s, &dest, NameRules::host()));
        let moves = !self.mods.ctrl && (self.mods.shift || one_volume);
        let kind = if moves { TransferKind::Move } else { TransferKind::Copy };
        if kind == TransferKind::Move && drag.pinned.is_some() {
            return None;
        }
        Some(DropTarget { dest, name: shortened(name, MENU_NAME_CHARS), kind })
    }

    /// Why what is being dragged cannot be moved, when that is so: it is, or
    /// holds, a folder that stays where it is.
    fn pinned_notice(&self) -> Option<String> {
        match &self.mode {
            Mode::Drag(DragState { pinned: Some(name), .. }) if !self.mods.ctrl => {
                Some(format!("{name} is not moved by dragging. Hold Ctrl to copy it."))
            }
            _ => None,
        }
    }

    /// The first of `paths` that is to stay where it is.
    ///
    /// Windows keeps track of some folders by their place: Desktop,
    /// Documents, Pictures, the user's own folder, and others. Explorer moves
    /// one by telling Windows where it has gone. Sift would only move the
    /// folder, and Windows would go on looking where it was. A drag is the
    /// easiest way there is to move a folder without meaning to, and the
    /// folder most people open first is the one that holds all of these.
    ///
    /// So a drag does not move a folder the window layer has named as one of
    /// them, or a place in the sidebar, or a folder that holds either.
    /// Copying one is harmless, and that it still does.
    fn stays_put<'p>(&self, paths: &'p [PathBuf]) -> Option<&'p Path> {
        let rules = NameRules::host();
        let fixed = || self.places.iter().map(|place| place.path.as_path()).chain(self.fixed.iter().map(PathBuf::as_path));
        paths.iter().map(PathBuf::as_path).find(|path| fixed().any(|kept| paths::holds(path, kept, rules)))
    }

    /// What the label that follows the pointer says during a drag: what is
    /// being dragged, and over somewhere it can go, what letting go would do.
    pub fn drag_label(&self, target: Option<&DropTarget>) -> Option<String> {
        let Mode::Drag(drag) = &self.mode else {
            return None;
        };
        Some(match target {
            Some(to) => {
                let verb = if to.kind == TransferKind::Move { "Move" } else { "Copy" };
                format!("{verb} {} to {}", drag.subject, to.name)
            }
            None => self.pinned_notice().unwrap_or_else(|| drag.subject.clone()),
        })
    }

    /// Which way the list is to scroll under a drag: up when it is held at
    /// the top of the list or over the column headers, down when it is held
    /// at the bottom or over the status bar, and only while there is further
    /// to go. A list that fills the window has most of its folders off
    /// screen, and something being dragged has to be able to reach them.
    fn drag_scroll(&self) -> Option<f64> {
        if !matches!(self.mode, Mode::Drag(_)) {
            return None;
        }
        let p = self.pointer?;
        let m = self.metrics();
        if m.rows.is_empty() || !(m.rows.x..m.window.right()).contains(&p.x) {
            return None;
        }
        let at_the_top = m.header.y..m.rows.y + DRAG_SCROLL_ZONE;
        let at_the_bottom = m.rows.bottom() - DRAG_SCROLL_ZONE..m.status.bottom();
        if at_the_top.contains(&p.y) {
            (self.scroll > 0.0).then_some(-1.0)
        } else if at_the_bottom.contains(&p.y) {
            (self.scroll < m.max_scroll(self.model.len())).then_some(1.0)
        } else {
            None
        }
    }

    pub fn scroll(&self) -> f64 {
        self.scroll
    }

    pub fn metrics(&self) -> Metrics {
        Metrics::new(self.size.0, self.size.1)
    }

    /// The sort the user last asked for, which may still be on its way.
    pub fn sort(&self) -> Sort {
        self.pending_order.as_ref().map_or(self.model.sort, |p| p.sort)
    }

    /// The filter the user last asked for, which may still be on its way.
    pub fn filter(&self) -> &str {
        self.pending_order.as_ref().map_or(self.model.filter.as_str(), |p| p.filter.as_str())
    }

    fn show_hidden(&self) -> bool {
        self.pending_order.as_ref().map_or(self.model.show_hidden, |p| p.show_hidden)
    }

    /// How many milliseconds the window may sleep before the picture changes on
    /// its own — a caret blinks, a "Loading…" notice is due, a status message
    /// expires. `None` means nothing will change until there is input or a
    /// worker reports back, so the window need not wake at all.
    ///
    /// This is what lets an idle window use no CPU: the window layer asks for
    /// exactly one repaint, at exactly the moment something is due.
    pub fn next_wake_ms(&self) -> Option<i64> {
        let now = self.now_ms;
        let mut due: Option<i64> = None;
        let mut at_most = |ms: i64| {
            let ms = ms.max(1);
            due = Some(due.map_or(ms, |d| d.min(ms)));
        };
        if !matches!(self.mode, Mode::Browse | Mode::Drag(_)) {
            // A text field has the keyboard: wake at the caret's next flip.
            at_most(CARET_BLINK_MS - now.rem_euclid(CARET_BLINK_MS));
        }
        if let Load::Loading { since_ms, .. } = &self.load {
            // Until the notice is showing, wake when it is due. Once it is up
            // nothing changes until the worker answers, and that wakes the
            // window by itself.
            let shows_at = since_ms + LOADING_NOTICE_MS;
            if now < shows_at {
                at_most(shows_at - now);
            }
        }
        if let Some(status) = &self.status {
            at_most(status.at_ms + status_ttl(status.level) - now + 1);
        }
        if self.drag_scroll().is_some() {
            // The list is scrolling under a drag, a frame at a time.
            at_most(DRAG_SCROLL_FRAME_MS);
        }
        due
    }

    /// Whether a command would do anything right now. Toolbar buttons dim on it.
    pub fn can(&self, cmd: Command) -> bool {
        match cmd {
            Command::GoBack => !self.back.is_empty(),
            Command::GoForward => !self.forward.is_empty(),
            Command::GoUp => self.dir().parent().is_some(),
            Command::Open => self.lead_entry().is_some(),
            // A folder is opened by Sift and by nothing else.
            Command::OpenWith => self.lead_entry().is_some_and(|e| !e.is_dir()),
            Command::Rename | Command::Delete | Command::NewFolder | Command::Paste => {
                self.activity.is_none() && self.has_subject(cmd)
            }
            Command::Copy | Command::Cut => self.selection.count() > 0,
            Command::StopOperation => self.activity.as_ref().is_some_and(|a| !a.stopping && a.kind.can_be_stopped()),
            Command::SelectAll
            | Command::InvertSelection
            | Command::Move(_)
            | Command::Extend(_) => !self.model.is_empty(),
            _ => true,
        }
    }

    fn lead_entry(&self) -> Option<&Entry> {
        self.selection.lead().and_then(|i| self.model.entry(i))
    }

    /// Whether a command that changes files has something to act on, leaving
    /// aside whether another operation is in its way.
    fn has_subject(&self, cmd: Command) -> bool {
        match cmd {
            Command::Rename => self.lead_entry().is_some(),
            Command::Delete => self.selection.count() > 0,
            // A folder that could not be read is not one to write into.
            Command::NewFolder | Command::Paste => self.load == Load::Idle,
            _ => true,
        }
    }

    fn lead_name(&self) -> Option<String> {
        self.lead_entry().map(|e| e.name.clone())
    }

    /// The path a file command applies to: the focused entry, else the directory.
    fn target_path(&self) -> PathBuf {
        match self.lead_entry() {
            Some(e) => self.dir().join(e.os_name()),
            None => self.dir().to_path_buf(),
        }
    }

    // ---- the three ways in -----------------------------------------------

    /// The user did something. `hits` is the hit map of the frame they saw.
    pub fn input(&mut self, ev: &InputEvent, hits: &HitMap) -> Vec<Effect> {
        let mut fx = Vec::new();
        match ev {
            InputEvent::Tick { now_ms } => self.tick(*now_ms),
            InputEvent::Resize { w, h } => {
                self.size = (*w, *h);
                self.clamp_scroll();
                // Where the menu was is no longer where anything is.
                self.close_menu();
            }
            InputEvent::Key { key, mods, .. } => self.on_key(*key, *mods, &mut fx),
            InputEvent::Text(s) => self.on_text(s, &mut fx),
            // To a text field, pasting is the text. To the list it is the
            // files on the clipboard, whatever text came with them.
            InputEvent::Paste(s) => {
                if matches!(self.mode, Mode::Browse) {
                    self.exec(Command::Paste, &mut fx);
                } else {
                    self.insert_text(s, &mut fx);
                }
            }
            InputEvent::PointerMove { pos } => self.on_pointer_move(*pos, hits),
            InputEvent::PointerDown { pos, button, mods } => {
                self.on_pointer_down(*pos, *button, *mods, hits, &mut fx);
            }
            InputEvent::PointerUp { pos, button } => {
                if *button == PointerButton::Primary {
                    self.dragging_thumb = None;
                    self.on_primary_up(*pos, hits, &mut fx);
                }
            }
            InputEvent::PointerLeave => self.pointer = None,
            InputEvent::PointerCancel => {
                self.dragging_thumb = None;
                self.end_drag();
            }
            InputEvent::Mods(mods) => self.mods = *mods,
            InputEvent::FilesHover { count } => self.incoming = *count,
            InputEvent::FilesDropped { paths } => self.on_files_dropped(paths, &mut fx),
            InputEvent::Wheel { dy } => {
                // Under an open panel the list does not scroll: the menu is
                // about rows that would no longer be where it points.
                if !matches!(self.mode, Mode::Palette(_) | Mode::Menu(_)) {
                    self.scroll -= f64::from(*dy);
                    self.clamp_scroll();
                }
            }
        }
        // Only the events that can change the listing or the selection pay for
        // rebuilding the status text. A tick arrives every frame and must not.
        if matches!(
            ev,
            InputEvent::Key { .. }
                | InputEvent::Text(_)
                | InputEvent::Paste(_)
                | InputEvent::PointerDown { .. }
                | InputEvent::PointerUp { .. }
                | InputEvent::FilesDropped { .. }
        ) {
            self.refresh_summaries();
        }
        self.catch_up(&mut fx);
        fx
    }

    /// Run a command by name, exactly as its shortcut or button would.
    pub fn run(&mut self, cmd: Command) -> Vec<Effect> {
        let mut fx = Vec::new();
        self.exec(cmd, &mut fx);
        self.catch_up(&mut fx);
        self.refresh_summaries();
        fx
    }

    /// Work finished somewhere else.
    pub fn event(&mut self, ev: Event) -> Vec<Effect> {
        let mut fx = Vec::new();
        match ev {
            Event::Loaded { generation, dir, result } => self.on_loaded(generation, dir, result, &mut fx),
            Event::Reordered { generation, order, listed, sort, filter, show_hidden } => {
                let wanted = self.pending_order.as_ref().is_some_and(|p| p.generation == generation);
                if wanted {
                    let old = self.model.order().to_vec();
                    self.model.install_order(order, listed, sort, &filter, show_hidden);
                    self.pending_order = None;
                    self.close_menu();
                    self.adopt_order(&old);
                    self.log.push(self.now_ms, "reordered", format!("{} shown", self.model.len()));
                } else {
                    self.log.push(self.now_ms, "stale", format!("order {generation} superseded"));
                }
            }
            Event::ShellDone { verb, path, result } => {
                let name = path.file_name().map_or_else(|| path.to_string_lossy(), |n| n.to_string_lossy());
                match result {
                    Ok(()) => self.log.push(self.now_ms, "shell", format!("{} {name}", verb.label())),
                    Err(e) => {
                        self.log.push(self.now_ms, "error", format!("{} {name}: {e}", verb.label()));
                        self.say(Level::Error, format!("Could not {} {name}: {e}", verb.label()));
                    }
                }
            }
            Event::Clipboard(Ok(text)) => self.insert_text(&text, &mut fx),
            Event::Clipboard(Err(e)) => self.say(Level::Warn, format!("Paste failed: {e}")),
            Event::Copied(Ok(())) => self.say(Level::Info, "Path copied".to_string()),
            Event::Copied(Err(e)) => self.say(Level::Error, format!("Copy failed: {e}")),
            Event::OpProgress { id, progress } => self.on_progress(id, progress),
            Event::OpDone { id, outcome } => self.on_op_done(id, outcome, &mut fx),
            Event::Trashed { id, result } => self.on_trashed(id, result),
            Event::FilesCopied { count, cut, result } => match result {
                Ok(()) => {
                    let what = how_many(count, None);
                    let then = if cut { "cut" } else { "copied" };
                    self.log.push(self.now_ms, "clipboard", format!("{what} {then}"));
                    self.say(Level::Info, format!("{what} {then}. Paste with Ctrl+V."));
                }
                Err(e) => {
                    self.log.push(self.now_ms, "error", format!("clipboard: {e}"));
                    self.say(Level::Error, format!("Could not put that on the clipboard: {e}"));
                }
            },
            Event::ClipboardFiles(result) => self.on_clipboard_files(result, &mut fx),
            Event::CutForgotten(Ok(())) => {}
            Event::CutForgotten(Err(e)) => self.log.push(self.now_ms, "error", format!("clipboard: {e}")),
            Event::FolderChanged { dir, many } => self.on_folder_changed(dir, many),
            Event::WatchFailed { dir, error } => {
                // Nothing is said in the window: the folder is not watched,
                // which is where every version before this one left it, and
                // refreshing by hand still works. It is in the log, so that
                // "it does not update itself" has an answer somewhere.
                self.log.push(self.now_ms, "watch", format!("{}: {error}", dir.display()));
            }
            Event::Backend { label } => {
                self.log.push(self.now_ms, "backend", label.clone());
                self.backend = label;
            }
            Event::KnownFolders { paths } => {
                self.fixed = paths.iter().map(|path| paths::tidy(path)).collect();
                self.log.push(self.now_ms, "known", format!("{} folders stay where they are", self.fixed.len()));
            }
            Event::Notice { level, text } => {
                let kind = if level == Level::Error { "error" } else { "notice" };
                self.log.push(self.now_ms, kind, text.clone());
                self.say(level, text);
            }
            Event::WorkerFailed { task, message } => {
                // Whatever was waiting on that worker is not going to arrive.
                self.pending_order = None;
                self.log.push(self.now_ms, "error", format!("{task}: {message}"));
                self.say(Level::Error, format!("Internal error while {task}: {message}"));
            }
        }
        self.catch_up(&mut fx);
        self.refresh_summaries();
        fx
    }

    // ---- commands --------------------------------------------------------

    fn exec(&mut self, cmd: Command, fx: &mut Vec<Effect>) {
        // Cursor movement is not logged: holding an arrow key would push every
        // other record out of the ring.
        if !matches!(cmd, Command::Move(_) | Command::Extend(_)) {
            self.log.push(self.now_ms, "command", cmd.spec().id);
        }
        let writes = matches!(cmd, Command::NewFolder | Command::Rename | Command::Delete | Command::Paste);
        if writes && self.activity.is_some() {
            // Said rather than ignored: a key that does nothing looks broken.
            // But only when the operation is all that is in the way.
            if self.has_subject(cmd) {
                self.say_busy();
            }
            return;
        }
        if !self.can(cmd) {
            return;
        }
        match cmd {
            Command::GoBack => {
                if let Some(v) = self.back.pop() {
                    self.begin_load(v.dir.clone(), Intent::Back(v), fx);
                }
            }
            Command::GoForward => {
                if let Some(v) = self.forward.pop() {
                    self.begin_load(v.dir.clone(), Intent::Forward(v), fx);
                }
            }
            Command::GoUp => {
                if let Some(parent) = self.dir().parent() {
                    let focus = self.dir().file_name().map(|n| n.to_string_lossy().into_owned());
                    self.begin_load(parent.to_path_buf(), Intent::Push { focus }, fx);
                }
            }
            Command::Refresh => self.reload(fx),
            Command::EditPath => {
                self.mode = Mode::EditPath(TextField::selected(&self.dir().to_string_lossy()));
            }
            Command::Open => {
                if let Some(i) = self.selection.lead() {
                    self.activate(i, fx);
                }
            }
            Command::OpenWith => {
                if self.can(Command::OpenWith) {
                    fx.push(Effect::Shell { verb: ShellVerb::OpenWith, path: self.target_path() });
                }
            }
            Command::Reveal => fx.push(Effect::Shell { verb: ShellVerb::Reveal, path: self.target_path() }),
            Command::Properties => {
                fx.push(Effect::Shell { verb: ShellVerb::Properties, path: self.target_path() });
            }
            Command::CopyPath => {
                fx.push(Effect::CopyText(self.target_path().to_string_lossy().into_owned()));
            }
            Command::NewFolder => {
                let dir = self.dir().to_path_buf();
                let request = Request::NewFolder { dir: dir.clone(), name: NEW_FOLDER.to_string() };
                self.start_op(ActivityKind::NewFolder, 1, dir, request, fx);
            }
            Command::Rename => self.begin_rename(),
            Command::Delete => {
                let paths = self.selected_paths();
                let only = self.only_selected_name();
                let id = self.next_op();
                let subject = how_many(paths.len(), only.as_deref());
                self.log.push(self.now_ms, "delete", format!("{subject} (operation {id})"));
                self.activity = Some(Activity {
                    id,
                    kind: ActivityKind::Delete,
                    count: paths.len(),
                    text: format!("Moving {subject} to the Recycle Bin\u{2026}"),
                    subject,
                    dir: self.dir().to_path_buf(),
                    fraction: None,
                    stopping: false,
                    at: self.selection.iter().next(),
                    into: None,
                });
                self.status = None;
                fx.push(Effect::Trash { id, paths });
            }
            Command::Copy | Command::Cut => {
                fx.push(Effect::CopyFiles { paths: self.selected_paths(), cut: cmd == Command::Cut });
            }
            Command::Paste => {
                // The answer is for the folder that was showing when it was asked.
                self.paste_into = Some(self.dir().to_path_buf());
                fx.push(Effect::ReadClipboardFiles);
            }
            Command::StopOperation => self.stop_op(fx),
            Command::Filter => self.mode = Mode::Filter(TextField::selected(self.filter())),
            Command::Palette => {
                self.mode = match self.mode {
                    Mode::Palette(_) => Mode::Browse,
                    _ => Mode::Palette(PaletteState::new()),
                };
            }
            Command::Sort(key) => {
                let sort = self.sort().clicking(key);
                let (filter, hidden) = (self.filter().to_string(), self.show_hidden());
                self.request_order(sort, filter, hidden, fx);
            }
            Command::ToggleHidden => {
                let (sort, filter, hidden) = (self.sort(), self.filter().to_string(), !self.show_hidden());
                self.request_order(sort, filter, hidden, fx);
                let text = if hidden { "Showing hidden files" } else { "Hiding hidden files" };
                self.say(Level::Info, text.to_string());
            }
            Command::SelectAll => {
                self.selection.resize(self.model.len());
                self.selection.select_all();
            }
            Command::InvertSelection => {
                self.selection.resize(self.model.len());
                self.selection.invert();
            }
            Command::Move(m) => self.move_lead(m, false),
            Command::Extend(m) => self.move_lead(m, true),
            Command::Cancel => self.cancel(fx),
            Command::ToggleDiagnostics => self.show_diag = !self.show_diag,
            Command::Quit => fx.push(Effect::Quit),
        }
    }

    /// Escape, one layer at a time: an open panel or a name being typed, then
    /// a filter, then a selection, then a file operation, then a load in
    /// progress.
    fn cancel(&mut self, fx: &mut Vec<Effect>) {
        match self.mode {
            Mode::Palette(_) | Mode::EditPath(_) | Mode::Rename(_) | Mode::Menu(_) | Mode::Drag(_) => {
                self.mode = Mode::Browse;
            }
            Mode::Filter(_) => {
                self.mode = Mode::Browse;
                self.set_filter(String::new(), fx);
            }
            Mode::Browse => {
                if !self.filter().is_empty() {
                    self.set_filter(String::new(), fx);
                } else if self.selection.count() > 0 {
                    self.selection.clear();
                } else if self.can(Command::StopOperation) {
                    self.stop_op(fx);
                } else if self.pending_load.take().is_some() {
                    // The scan still finishes; its answer no longer matches a
                    // pending request and is discarded on arrival.
                    self.load = Load::Idle;
                    self.say(Level::Info, "Cancelled".to_string());
                }
            }
        }
    }

    fn move_lead(&mut self, m: Motion, extend: bool) {
        let len = self.model.len();
        if len == 0 {
            return;
        }
        self.selection.resize(len);
        let page = isize::try_from(self.metrics().page_rows()).unwrap_or(1);
        let all = isize::try_from(len).unwrap_or(isize::MAX);
        let delta = match m {
            Motion::Up => -1,
            Motion::Down => 1,
            Motion::PageUp => -page,
            Motion::PageDown => page,
            Motion::Home => -all,
            Motion::End => all,
        };
        if self.selection.lead().is_none() && m == Motion::End {
            // With no focus yet, End means the last row, not the first.
            self.selection.select_only(len - 1);
        } else {
            self.selection.move_lead(delta, extend, len);
        }
        if let Some(lead) = self.selection.lead() {
            self.ensure_visible(lead);
        }
    }

    /// Open the row at display position `pos`: enter a folder, hand a file to the
    /// shell.
    fn activate(&mut self, pos: usize, fx: &mut Vec<Effect>) {
        let Some(entry) = self.model.entry(pos) else {
            return;
        };
        let path = self.dir().join(entry.os_name());
        if entry.is_dir() {
            self.begin_load(path, Intent::Push { focus: None }, fx);
        } else {
            let text = format!("Opening {}", entry.name);
            self.say(Level::Info, text);
            fx.push(Effect::Shell { verb: ShellVerb::Open, path });
        }
    }

    // ---- navigation ------------------------------------------------------

    /// Go to `dir`. Going to where we already are is a refresh, not a history entry.
    fn navigate(&mut self, dir: PathBuf, fx: &mut Vec<Effect>) {
        if dir == self.dir() && self.pending_load.is_none() {
            self.reload(fx);
        } else {
            self.begin_load(dir, Intent::Push { focus: None }, fx);
        }
    }

    fn reload(&mut self, fx: &mut Vec<Effect>) {
        self.reload_then(Then::default(), fx);
    }

    /// Read the folder on screen again. It comes back under the filter it
    /// has, unless `then` says to show something that filter would hide.
    fn reload_then(&mut self, then: Then, fx: &mut Vec<Effect>) {
        let hides = then.reveal && !then.select.iter().all(|name| matches_filter(name, self.filter()));
        let filter = if hides { String::new() } else { self.filter().to_string() };
        let intent = Intent::Reload { lead: self.lead_name(), scroll: self.scroll, then };
        self.begin_load_filtered(self.dir().to_path_buf(), intent, filter, fx);
    }

    /// Read the list again if a file operation has left it out of date and
    /// nothing else is going on. While a field has the keyboard the list
    /// waits: a reload would take the field away from whoever is typing in it.
    /// It waits for an open menu in the same way, so that the rows a menu is
    /// about do not move under it.
    fn catch_up(&mut self, fx: &mut Vec<Effect>) {
        if self.stale.is_some() && matches!(self.mode, Mode::Browse) && self.pending_load.is_none() {
            let then = self.stale.take().unwrap_or_default();
            self.reload_then(then, fx);
        }
    }

    /// A path typed into the address bar. Relative paths are taken from the
    /// current directory; surrounding quotes (as "Copy as path" adds) are removed.
    ///
    /// What was typed is tidied before anything is done with it, so `..` goes
    /// where Up goes, `.` is the folder already shown, and on Windows `D:` is the
    /// root of that drive. Kept as typed, `..` would become part of the current
    /// folder's name: a breadcrumb called `..`, an Up that leads back down, and
    /// tags that no longer match because the text of the path has changed.
    fn go_to_typed(&mut self, typed: &str, fx: &mut Vec<Effect>) {
        let trimmed = typed.trim().trim_matches('"').trim();
        if trimmed.is_empty() {
            return;
        }
        let path = Path::new(trimmed);
        // `join` already does the right thing with the two half-absolute forms
        // Windows has: `\Users` keeps the current drive, and `D:work` replaces
        // the whole path, leaving the missing root for `tidy` to supply.
        let dir = if path.is_absolute() { path.to_path_buf() } else { self.dir().join(path) };
        self.navigate(paths::tidy(&dir), fx);
    }

    fn begin_load(&mut self, dir: PathBuf, intent: Intent, fx: &mut Vec<Effect>) {
        self.begin_load_filtered(dir, intent, String::new(), fx);
    }

    fn begin_load_filtered(&mut self, dir: PathBuf, intent: Intent, filter: String, fx: &mut Vec<Effect>) {
        self.close_menu();
        self.generation += 1;
        let generation = self.generation;
        self.log.push(self.now_ms, "navigate", format!("{} (request {generation})", dir.display()));
        // Whatever this load is for, the list is about to be fresh.
        self.stale = None;
        self.pending_load = Some(PendingLoad { generation, intent });
        self.load = Load::Loading { dir: dir.clone(), since_ms: self.now_ms };
        self.mode = Mode::Browse;
        fx.push(Effect::Load {
            generation,
            dir,
            meta: Arc::clone(&self.meta),
            now_ms: self.now_ms,
            sort: self.sort(),
            filter,
            show_hidden: self.show_hidden(),
        });
    }

    /// The folder on screen changed on disk, changed by something that is
    /// not this application. It is read again the way a list left out of
    /// date by a file operation is: as soon as nothing else has the
    /// keyboard, under the filter it has, with its selection and its scroll
    /// kept — the reload a refresh asks for, not a second way of merging.
    fn on_folder_changed(&mut self, dir: PathBuf, many: bool) {
        if dir != self.dir() {
            // An answer from a watch that has been replaced: it was already
            // on its way when the folder changed.
            self.log.push(self.now_ms, "stale", format!("change in {}", dir.display()));
            return;
        }
        if many {
            self.log.push(
                self.now_ms,
                "changed",
                format!("{} changed too fast to follow; reading it in full", dir.display()),
            );
        } else {
            self.log.push(self.now_ms, "changed", dir.display().to_string());
        }
        // An operation's own account of what the reload is for — what to
        // select, what to reveal — may already be waiting, and is the
        // better one. It is left as it is.
        if self.stale.is_none() {
            self.stale = Some(Then::default());
        }
    }

    fn on_loaded(
        &mut self,
        generation: u64,
        dir: PathBuf,
        result: Result<Box<Model>, ScanError>,
        fx: &mut Vec<Effect>,
    ) {
        let pending = match self.pending_load.take() {
            Some(p) if p.generation == generation => p,
            other => {
                // An answer to a question nobody is asking any more.
                self.pending_load = other;
                self.log.push(self.now_ms, "stale", format!("{} (request {generation})", dir.display()));
                return;
            }
        };
        let model = match result {
            Ok(model) => *model,
            Err(error) => {
                self.log.push(self.now_ms, "error", error.to_string());
                if error == ScanError::Cancelled {
                    self.load = Load::Idle;
                } else {
                    self.failure = error.to_string();
                    self.failure_hint = error.hint();
                    self.say(Level::Error, error.to_string());
                    self.load = Load::Failed { dir, error };
                }
                return;
            }
        };

        // Other rows are about to be on screen. A menu opened while this
        // answer was on its way is about the rows that are leaving.
        self.close_menu();
        let here = Visit { dir: self.dir().to_path_buf(), scroll: self.scroll, lead: self.lead_name() };
        let mut then = Then::default();
        let (focus, scroll) = match pending.intent {
            Intent::Initial => (None, 0.0),
            Intent::Push { focus } => {
                self.back.push(here);
                if self.back.len() > HISTORY_LIMIT {
                    self.back.remove(0);
                }
                self.forward.clear();
                (focus, 0.0)
            }
            // A failed Back or Forward never reaches this point, and the visit it
            // carried is dropped with it: a folder that no longer exists should
            // not stay in the history to fail again.
            Intent::Back(v) => {
                self.forward.push(here);
                (v.lead, v.scroll)
            }
            Intent::Forward(v) => {
                self.back.push(here);
                (v.lead, v.scroll)
            }
            Intent::Reload { lead, scroll, then: after } => {
                then = after;
                (lead, scroll)
            }
        };

        self.model = model;
        // Any re-sort in flight was for the listing that just went away.
        self.order_generation += 1;
        self.pending_order = None;
        self.selection = Selection::new(self.model.len());
        self.crumbs = crumbs_for(self.dir());
        self.scroll = scroll;
        self.clamp_scroll();
        if let Some(pos) = focus.and_then(|name| self.model.position_of_name(&name)) {
            self.selection.select_only(pos);
            self.ensure_visible(pos);
        }
        self.load = Load::Idle;
        let after_operation = then.after_operation;
        self.arrive(then);
        self.typed.clear();
        self.last_click = None;
        self.dragging_thumb = None;
        let unreadable = self.model.data.unreadable;
        self.log.push(
            self.now_ms,
            "loaded",
            format!("{} ({} entries)", self.dir().display(), self.model.data.entries.len()),
        );
        if after_operation {
            // What the status bar says is how the operation went, and reading
            // the folder again has nothing to add to that.
        } else if unreadable > 0 {
            self.say(Level::Warn, format!("{unreadable} items here could not be read"));
        } else if matches!(self.status, Some(Status { level: Level::Error, .. })) {
            // The error on screen was about getting somewhere; we have arrived.
            self.status = None;
        }

        // The folder now on screen is the one to watch for changes made by
        // anything else. Asked for here, where which folder that is has
        // settled, and only when it is not the one already asked for: a
        // reload of the folder being watched asks for nothing, so a watch
        // that failed is not retried by every refresh.
        if self.watching.as_deref() != Some(self.dir()) {
            let dir = self.dir().to_path_buf();
            self.watching = Some(dir.clone());
            fx.push(Effect::Watch { dir });
        }
    }

    // ---- ordering --------------------------------------------------------

    fn set_filter(&mut self, filter: String, fx: &mut Vec<Effect>) {
        if filter == self.filter() {
            return;
        }
        let (sort, hidden) = (self.sort(), self.show_hidden());
        self.request_order(sort, filter, hidden, fx);
    }

    fn request_order(&mut self, sort: Sort, filter: String, show_hidden: bool, fx: &mut Vec<Effect>) {
        self.close_menu();
        self.order_generation += 1;
        if self.model.data.entries.len() <= INLINE_ORDER_LIMIT {
            self.pending_order = None;
            let old = self.model.order().to_vec();
            self.model.reorder(sort, &filter, show_hidden);
            self.adopt_order(&old);
        } else {
            let generation = self.order_generation;
            self.pending_order =
                Some(PendingOrder { generation, sort, filter: filter.clone(), show_hidden });
            fx.push(Effect::Reorder {
                generation,
                data: Arc::clone(&self.model.data),
                sort,
                filter,
                show_hidden,
            });
        }
    }

    /// After the order changed: keep the same files selected, and keep the focused
    /// one on screen.
    fn adopt_order(&mut self, old: &[u32]) {
        self.selection =
            self.selection.remapped(old, self.model.order(), self.model.data.entries.len());
        // A name being typed stays over its row, wherever the row went, and
        // is given up if the row is no longer shown.
        if let Mode::Rename(rename) = &mut self.mode {
            match self.model.position_of_name(&rename.name) {
                Some(pos) => rename.pos = pos,
                None => self.mode = Mode::Browse,
            }
        }
        self.clamp_scroll();
        if let Some(lead) = self.selection.lead() {
            self.ensure_visible(lead);
        }
    }

    // ---- file operations --------------------------------------------------

    fn next_op(&mut self) -> u64 {
        self.op_seq += 1;
        self.op_seq
    }

    /// The selected rows, as paths.
    fn selected_paths(&self) -> Vec<PathBuf> {
        let dir = self.dir();
        self.selection.iter().filter_map(|i| self.model.entry(i)).map(|e| dir.join(e.os_name())).collect()
    }

    /// The name of the selected row when exactly one is.
    fn only_selected_name(&self) -> Option<String> {
        if self.selection.count() != 1 {
            return None;
        }
        self.selection.iter().next().and_then(|i| self.model.entry(i)).map(|e| e.name.clone())
    }

    /// Hand a request to whatever performs file operations, and remember that
    /// it is running.
    fn start_op(&mut self, kind: ActivityKind, count: usize, dir: PathBuf, request: Request, fx: &mut Vec<Effect>) {
        let id = self.next_op();
        let subject = how_many(count, None);
        let text = match kind {
            ActivityKind::NewFolder => "Making a folder\u{2026}".to_string(),
            ActivityKind::Rename => "Renaming\u{2026}".to_string(),
            ActivityKind::Copy => format!("Copying {subject}\u{2026}"),
            ActivityKind::Move => format!("Moving {subject}\u{2026}"),
            ActivityKind::Delete => format!("Moving {subject} to the Recycle Bin\u{2026}"),
        };
        self.log.push(self.now_ms, "operation", format!("{id}: {text}"));
        self.activity = Some(Activity {
            id,
            kind,
            count,
            subject,
            dir,
            text,
            fraction: None,
            stopping: false,
            at: None,
            into: None,
        });
        // Whatever the status bar was saying, it now says this.
        self.status = None;
        fx.push(Effect::FileOp { id, request });
    }

    /// Say that an operation is in the way, and what can be done about it.
    fn say_busy(&mut self) {
        let text = if self.can(Command::StopOperation) { BUSY_OR_STOP } else { BUSY };
        self.say(Level::Warn, text.to_string());
    }

    /// The notice that an operation is in the way says so for a few seconds.
    /// Once that operation has ended, or has been told to stop, the notice is
    /// no longer true; it goes then, rather than when its time is up.
    fn busy_notice_is_over(&mut self) {
        if self.status.as_ref().is_some_and(|s| s.text == BUSY || s.text == BUSY_OR_STOP) {
            self.status = None;
        }
    }

    fn stop_op(&mut self, fx: &mut Vec<Effect>) {
        let Some(activity) = self.activity.as_mut() else {
            return;
        };
        if activity.stopping || !activity.kind.can_be_stopped() {
            return;
        }
        activity.stopping = true;
        activity.text = "Stopping\u{2026}".to_string();
        fx.push(Effect::StopOp { id: activity.id });
        // "Stopping…" is the answer to what was just asked. A message still
        // in the bar from before would be drawn over it, and the one most
        // likely to be there says "or stop it".
        self.status = None;
    }

    /// Start typing over the focused row's name, with everything before the
    /// extension selected: what is usually changed is the name, not the kind.
    fn begin_rename(&mut self) {
        let Some(pos) = self.selection.lead() else {
            return;
        };
        let Some(entry) = self.model.entry(pos) else {
            return;
        };
        let name = entry.name.clone();
        let mut field = TextField::new(&name);
        field.select(0, ops::stem_len(&name, entry.is_dir()));
        self.selection.resize(self.model.len());
        self.selection.select_only(pos);
        self.ensure_visible(pos);
        self.mode = Mode::Rename(RenameState { field, name, pos });
    }

    /// Enter, or a click elsewhere, while a name is being typed.
    ///
    /// A name that cannot be used is said so and the field stays, so that it
    /// can be put right rather than typed again.
    fn commit_rename(&mut self, fx: &mut Vec<Effect>) {
        let Mode::Rename(rename) = std::mem::replace(&mut self.mode, Mode::Browse) else {
            return;
        };
        let to = rename.field.text().trim().to_string();
        if to == rename.name {
            return;
        }
        if let Err(why) = ops::check_name(&to, NameRules::host()) {
            self.say(Level::Error, format!("That name cannot be used: {why}"));
            self.mode = Mode::Rename(rename);
            return;
        }
        if self.activity.is_some() {
            self.say_busy();
            self.mode = Mode::Rename(rename);
            return;
        }
        // The row has to be the one the field was opened over.
        let Some(entry) = self.model.entry(rename.pos).filter(|e| e.name == rename.name) else {
            return;
        };
        let dir = self.dir().to_path_buf();
        let request = Request::Rename { path: dir.join(entry.os_name()), to };
        self.start_op(ActivityKind::Rename, 1, dir, request, fx);
    }

    fn on_progress(&mut self, id: u64, progress: Progress) {
        let Some(activity) = self.activity.as_mut().filter(|a| a.id == id && !a.stopping) else {
            return;
        };
        let verb = match activity.kind {
            ActivityKind::Copy => "Copying",
            ActivityKind::Move => "Moving",
            ActivityKind::NewFolder | ActivityKind::Rename | ActivityKind::Delete => return,
        };
        let done = progress.items_done.min(progress.items_total);
        let mut text = format!("{verb} {done} of {}", progress.items_total);
        if progress.bytes_total > 0 {
            let of = format_size(progress.bytes_total);
            text.push_str(&format!(" \u{00B7} {} of {of}", format_size(progress.bytes_done.min(progress.bytes_total))));
        }
        activity.text = text;
        let part = |done: u64, total: u64| (total > 0).then(|| (done.min(total) as f64 / total as f64) as f32);
        activity.fraction =
            part(progress.bytes_done, progress.bytes_total).or_else(|| part(progress.items_done, progress.items_total));
    }

    fn on_op_done(&mut self, id: u64, outcome: Outcome, fx: &mut Vec<Effect>) {
        let Some(activity) = self.activity.take_if(|a| a.id == id) else {
            self.log.push(self.now_ms, "stale", format!("operation {id} is not the one running"));
            return;
        };
        self.busy_notice_is_over();
        // The status bar will name the first failure, briefly. The log has
        // each of them, with the whole path.
        for failure in &outcome.failures {
            self.log.push(self.now_ms, "error", failure.to_string());
        }
        // What it made, by name, if it was made in the folder on screen.
        let here = activity.dir == self.dir();
        let made: Vec<String> = if here {
            outcome.created.iter().filter(|p| p.parent() == Some(activity.dir.as_path())).map(|p| leaf(p)).collect()
        } else {
            Vec::new()
        };
        let first = outcome.failures.first();
        let quick = matches!(activity.kind, ActivityKind::NewFolder | ActivityKind::Rename);
        let mut then = Then { select: made, reveal: quick, after_operation: true, ..Then::default() };
        match activity.kind {
            ActivityKind::NewFolder => match (outcome.created.first(), first) {
                (Some(folder), _) => {
                    self.log.push(self.now_ms, "made", folder.display().to_string());
                    then.rename = here;
                }
                (None, Some(e)) => self.say(Level::Error, format!("Could not make a folder: {}", e.reason())),
                (None, None) => {}
            },
            ActivityKind::Rename => match (outcome.created.first(), first) {
                (Some(renamed), _) => self.log.push(self.now_ms, "renamed", renamed.display().to_string()),
                (None, Some(e)) => self.say(Level::Error, format!("Could not rename: {}", e.reason())),
                (None, None) => {}
            },
            ActivityKind::Copy | ActivityKind::Move => {
                let moved = activity.kind == ActivityKind::Move;
                let (level, text) = transfer_summary(moved, activity.count, &outcome, activity.into.as_deref());
                self.log.push(self.now_ms, if moved { "moved" } else { "copied" }, text.clone());
                self.say(level, text);
                // Once all of it has been moved, what the clipboard lists is
                // no longer where it says. After anything less the list is
                // left, so that pasting again can finish the job.
                let complete = !outcome.created.is_empty() && outcome.failed == 0 && !outcome.cancelled;
                if let Some(paths) = self.cut_sources.take().filter(|_| complete) {
                    fx.push(Effect::ForgetCut { paths });
                }
            }
            // A delete is answered by `Trashed`, never by this.
            ActivityKind::Delete => {}
        }
        // One that never began has changed nothing, and there is nothing to
        // read again. Answering a refusal with a request would also be a way
        // to go round in circles.
        if !matches!(outcome.failures.as_slice(), [OpError::NotAttached | OpError::WorkerGone]) {
            self.stale = Some(then);
        }
    }

    fn on_trashed(&mut self, id: u64, result: Result<Trashed, TrashError>) {
        let Some(activity) = self.activity.take_if(|a| a.id == id) else {
            self.log.push(self.now_ms, "stale", format!("operation {id} is not the one running"));
            return;
        };
        self.busy_notice_is_over();
        let (asked, what) = (activity.count, activity.subject.as_str());
        match result {
            Ok(Trashed { recycled, stopped_by: None }) if recycled >= asked => {
                self.log.push(self.now_ms, "deleted", what.to_string());
                self.say(Level::Info, format!("Moved {what} to the Recycle Bin"));
            }
            Ok(Trashed { recycled, stopped_by }) => {
                // Some of it, or none of it, with the first reason there was.
                let mut text = if recycled == 0 {
                    "Nothing was deleted".to_string()
                } else {
                    format!("Moved {recycled} of {asked} to the Recycle Bin")
                };
                if let Some(why) = &stopped_by {
                    text.push_str(&format!(" \u{00B7} {why}"));
                }
                self.log.push(self.now_ms, "error", format!("delete: {text}"));
                if let Some(path) = stopped_by.as_ref().and_then(TrashError::path) {
                    // The message names it briefly; this is where it is.
                    self.log.push(self.now_ms, "error", format!("delete: {}", path.display()));
                }
                self.say(Level::Error, text);
            }
            Err(e) => {
                self.log.push(self.now_ms, "error", format!("delete: {e}"));
                if let Some(path) = e.path() {
                    // As above: the message names it briefly.
                    self.log.push(self.now_ms, "error", format!("delete: {}", path.display()));
                }
                self.say(Level::Error, format!("Could not delete: {e}"));
                // It was never put to the system, so nothing has changed and
                // there is nothing to read again. A failure inside Sift is the
                // exception: how far that got is not known.
                if !matches!(e, TrashError::Panicked { .. }) {
                    return;
                }
            }
        }
        let at = activity.at.filter(|_| activity.dir == self.dir());
        self.stale = Some(Then { at, after_operation: true, ..Then::default() });
    }

    fn on_clipboard_files(&mut self, result: Result<ClipboardFiles, ClipboardError>, fx: &mut Vec<Effect>) {
        let Some(dest) = self.paste_into.take() else {
            // Nobody asked, or they asked and were already answered.
            return;
        };
        match result {
            Err(e) => {
                self.log.push(self.now_ms, "error", format!("paste: {e}"));
                self.say(Level::Warn, format!("Paste failed: {e}"));
            }
            Ok(files) if files.paths.is_empty() => {
                self.say(Level::Info, "Nothing to paste: the clipboard holds no files".to_string());
            }
            Ok(_) if self.activity.is_some() => self.say_busy(),
            Ok(files) => {
                let (kind, transfer) = if files.cut {
                    (ActivityKind::Move, TransferKind::Move)
                } else {
                    (ActivityKind::Copy, TransferKind::Copy)
                };
                let count = files.paths.len();
                // Kept for afterwards: once they have been moved, these are
                // what the clipboard is asked to let go of.
                self.cut_sources = files.cut.then(|| files.paths.clone());
                let request = Request::Transfer { kind: transfer, sources: files.paths, dest: dest.clone() };
                self.start_op(kind, count, dest, request, fx);
            }
        }
    }

    /// A folder has been read again: select what an operation left behind,
    /// and start naming a folder that is new.
    fn arrive(&mut self, then: Then) {
        // One pass over the rows, however many names there are: a paste of
        // thousands into a folder of thousands must not be their product.
        let picked: Vec<usize> = if then.select.is_empty() {
            Vec::new()
        } else {
            let wanted: HashSet<&str> = then.select.iter().map(String::as_str).collect();
            (0..self.model.len())
                .filter(|&pos| self.model.entry(pos).is_some_and(|e| wanted.contains(e.name.as_str())))
                .collect()
        };
        if let Some((&first, rest)) = picked.split_first() {
            // The last one touched becomes the focus, so the first goes last.
            self.selection.resize(self.model.len());
            match rest.split_last() {
                Some((&last, between)) => {
                    self.selection.select_only(last);
                    for &pos in between.iter().rev() {
                        self.selection.toggle(pos);
                    }
                    self.selection.toggle(first);
                }
                None => self.selection.select_only(first),
            }
            self.ensure_visible(first);
        } else if let Some(at) = then.at.filter(|_| !self.model.is_empty() && self.selection.count() == 0) {
            let pos = at.min(self.model.len() - 1);
            self.selection.resize(self.model.len());
            self.selection.select_only(pos);
            self.ensure_visible(pos);
        }
        if then.rename {
            self.begin_rename();
        }
    }

    // ---- keyboard --------------------------------------------------------

    fn on_key(&mut self, key: Key, mods: Mods, fx: &mut Vec<Effect>) {
        if matches!(self.mode, Mode::Menu(_)) {
            return self.on_menu_key(key, mods, fx);
        }
        if matches!(self.mode, Mode::Drag(_)) {
            // Esc lets go of what is being dragged, where it was. No other
            // key does anything until the button comes up: a Delete pressed
            // during a drag must never be a delete of what is being dragged.
            if key == Key::Escape {
                self.end_drag();
            }
            return;
        }
        let chord = Chord::new(mods, key);
        let plain = mods == Mods::NONE;
        let typed = match &mut self.mode {
            Mode::Browse => command::resolve(chord, false).map_or(Typed::Nothing, Typed::Run),
            Mode::EditPath(field) => {
                if plain && key == Key::Enter {
                    Typed::GoTo(field.text().to_string())
                } else if field.key(key, mods) {
                    Typed::Nothing
                } else if is_paste(chord) {
                    Typed::Paste
                } else {
                    command::resolve(chord, true).map_or(Typed::Nothing, Typed::Run)
                }
            }
            Mode::Filter(field) => {
                if plain && key == Key::Enter {
                    Typed::FocusList
                } else if let Some(m) = list_motion(key).filter(|_| !mods.ctrl && !mods.alt) {
                    // Arrowing through the matches while still typing the filter.
                    Typed::Run(if mods.shift { Command::Extend(m) } else { Command::Move(m) })
                } else if field.key(key, mods) {
                    Typed::FilterChanged(field.text().to_string())
                } else if is_paste(chord) {
                    Typed::Paste
                } else {
                    command::resolve(chord, true).map_or(Typed::Nothing, Typed::Run)
                }
            }
            Mode::Palette(p) => {
                if plain && key == Key::Enter {
                    Typed::RunFromPalette(p.rows.get(p.highlight).map(|r| r.command))
                } else if plain && key == Key::Down {
                    p.highlight = (p.highlight + 1).min(p.rows.len().saturating_sub(1));
                    Typed::Nothing
                } else if plain && key == Key::Up {
                    p.highlight = p.highlight.saturating_sub(1);
                    Typed::Nothing
                } else if p.field.key(key, mods) {
                    p.search();
                    Typed::Nothing
                } else if is_paste(chord) {
                    Typed::Paste
                } else {
                    command::resolve(chord, true).map_or(Typed::Nothing, Typed::Run)
                }
            }
            Mode::Rename(r) => {
                if plain && key == Key::Enter {
                    Typed::CommitRename
                } else if r.field.key(key, mods) {
                    Typed::Nothing
                } else if is_paste(chord) {
                    Typed::Paste
                } else {
                    command::resolve(chord, true).map_or(Typed::Nothing, Typed::Run)
                }
            }
            // Their keys were taken above.
            Mode::Menu(_) | Mode::Drag(_) => Typed::Nothing,
        };
        match typed {
            Typed::Nothing => {}
            Typed::Run(cmd) => self.exec(cmd, fx),
            Typed::GoTo(text) => {
                self.mode = Mode::Browse;
                self.go_to_typed(&text, fx);
            }
            Typed::FilterChanged(text) => self.set_filter(text, fx),
            Typed::FocusList => self.mode = Mode::Browse,
            Typed::RunFromPalette(cmd) => {
                self.mode = Mode::Browse;
                if let Some(cmd) = cmd {
                    self.exec(cmd, fx);
                }
            }
            Typed::Paste => fx.push(Effect::ReadClipboard),
            Typed::CommitRename => self.commit_rename(fx),
        }
    }

    /// A key while a menu is open. The menu has the keyboard until it closes,
    /// and no key reaches the list under it: a Delete pressed at a menu must
    /// never be a delete of the selection.
    ///
    /// The arrows walk the entries that can be chosen and pass over the rest.
    fn on_menu_key(&mut self, key: Key, mods: Mods, fx: &mut Vec<Effect>) {
        if mods != Mods::NONE {
            return;
        }
        let (open, highlight) = match &self.mode {
            Mode::Menu(menu) => {
                let open: Vec<usize> =
                    (0..menu.items.len()).filter(|&i| self.can(menu.items[i].command)).collect();
                (open, menu.highlight)
            }
            _ => return,
        };
        let at = highlight.and_then(|h| open.iter().position(|&i| i == h));
        let next = match key {
            Key::Escape => {
                self.mode = Mode::Browse;
                return;
            }
            Key::Enter => {
                if let Some(h) = highlight {
                    self.choose_from_menu(h, fx);
                }
                return;
            }
            Key::Down => match at {
                Some(k) => open.get((k + 1) % open.len()),
                None => open.first(),
            },
            Key::Up => match at {
                Some(k) => open.get((k + open.len() - 1) % open.len()),
                None => open.last(),
            },
            Key::Home => open.first(),
            Key::End => open.last(),
            _ => return,
        };
        if let (Mode::Menu(menu), Some(&next)) = (&mut self.mode, next) {
            menu.highlight = Some(next);
        }
    }

    /// Run the entry of the open menu at `i`, if it can be run now. One that is
    /// greyed out is not chosen, and the menu stays.
    fn choose_from_menu(&mut self, i: usize, fx: &mut Vec<Effect>) {
        let cmd = match &self.mode {
            Mode::Menu(menu) => menu.items.get(i).map(|item| item.command),
            _ => None,
        };
        let Some(cmd) = cmd.filter(|&c| self.can(c)) else {
            return;
        };
        self.mode = Mode::Browse;
        self.exec(cmd, fx);
    }

    /// A menu is about the rows as they were when it opened. Whatever changes
    /// the rows closes it, so that what it does is never done to other rows:
    /// a folder asked for or arriving, another order, a window of another
    /// size. A list
    /// left out of date by a file operation is not read again until the menu
    /// has closed (see `catch_up`).
    ///
    /// A drag ends with it, and for the same reason: both are about rows
    /// where they are, and this is called when the rows are about to be
    /// somewhere else.
    fn close_menu(&mut self) {
        if matches!(self.mode, Mode::Menu(_)) {
            self.mode = Mode::Browse;
        }
        self.end_drag();
    }

    /// Let go of whatever the button is holding, without dropping it.
    fn end_drag(&mut self) {
        self.press = None;
        if matches!(self.mode, Mode::Drag(_)) {
            self.mode = Mode::Browse;
        }
    }

    /// The pointer has moved far enough with the button down on a row: what
    /// is selected is now being dragged.
    fn begin_drag(&mut self, since_ms: i64) {
        if !matches!(self.mode, Mode::Browse) {
            return;
        }
        let sources = self.selected_paths();
        if sources.is_empty() {
            return;
        }
        let subject = how_many(sources.len(), self.only_selected_name().as_deref());
        let pinned = self.stays_put(&sources).map(paths::name_for_message);
        self.mode = Mode::Drag(DragState { sources, subject, since_ms, pinned });
        // The press that began it was not a click, so the next press on the
        // same row is not the second click of two.
        self.last_click = None;
    }

    /// The primary button came up at `pos`.
    ///
    /// After a press that never moved it finishes the click. After a drag it
    /// is the drop: over somewhere the things can go they are moved or copied
    /// there, and anywhere else nothing happens.
    fn on_primary_up(&mut self, pos: Point, hits: &HitMap, fx: &mut Vec<Effect>) {
        if let Some(press) = self.press.take() {
            self.selection.resize(self.model.len());
            match press.at_release {
                AtRelease::Nothing => {}
                AtRelease::SelectOnly => self.selection.select_only(press.row),
                AtRelease::Unselect => {
                    if self.selection.contains(press.row) {
                        self.selection.toggle(press.row);
                    }
                }
            }
            return;
        }
        if !matches!(self.mode, Mode::Drag(_)) {
            return;
        }
        self.pointer = Some(pos);
        let target = self.drop_target(hits.at(pos));
        // The label at the pointer said why it could not be moved. The label
        // has gone now, and the status bar says it once more.
        let pinned = self.pinned_notice();
        let Mode::Drag(drag) = std::mem::replace(&mut self.mode, Mode::Browse) else {
            return;
        };
        let Some(target) = target else {
            if let Some(why) = pinned {
                self.say(Level::Info, why);
            }
            return;
        };
        if self.now_ms - drag.since_ms < DRAG_MIN_MS {
            let done = if target.kind == TransferKind::Move { "moved" } else { "copied" };
            self.say(Level::Info, format!("Too quick to be a drag: nothing was {done}"));
            return;
        }
        if self.activity.is_some() {
            return self.say_busy();
        }
        let (kind, doing) = match target.kind {
            TransferKind::Move => (ActivityKind::Move, "Moving"),
            TransferKind::Copy => (ActivityKind::Copy, "Copying"),
        };
        let count = drag.sources.len();
        let request = Request::Transfer { kind: target.kind, sources: drag.sources, dest: target.dest.clone() };
        self.start_op(kind, count, target.dest, request, fx);
        if let Some(activity) = self.activity.as_mut() {
            activity.text = format!("{doing} {} to {}\u{2026}", drag.subject, target.name);
            activity.into = Some(target.name);
        }
    }

    /// Files dragged from another program were let go of over the window.
    ///
    /// They are copied into the folder on screen, and never moved. The window
    /// answers "copy" to the program they come from, which then leaves its
    /// own alone; and where in the window they were let go of is not
    /// reported, so the folder on screen is the only place they can be meant
    /// for. Any of them that is already in this folder is left out: dropped
    /// back where it came from, it is not asking for a copy of itself.
    fn on_files_dropped(&mut self, paths: &[PathBuf], fx: &mut Vec<Effect>) {
        self.incoming = 0;
        if paths.is_empty() {
            return;
        }
        self.close_menu();
        if !self.has_subject(Command::Paste) {
            self.say(Level::Warn, "Nothing was copied: this folder has not been read".to_string());
            return;
        }
        let dest = self.dir().to_path_buf();
        let sources: Vec<PathBuf> = paths.iter().filter(|p| p.parent() != Some(dest.as_path())).cloned().collect();
        if sources.is_empty() {
            self.say(Level::Info, "Already in this folder".to_string());
            return;
        }
        if self.activity.is_some() {
            return self.say_busy();
        }
        let count = sources.len();
        self.log.push(self.now_ms, "dropped", format!("{} from another program", how_many(count, None)));
        let request = Request::Transfer { kind: TransferKind::Copy, sources, dest: dest.clone() };
        self.start_op(ActivityKind::Copy, count, dest, request, fx);
    }

    fn on_text(&mut self, text: &str, fx: &mut Vec<Effect>) {
        if matches!(self.mode, Mode::Browse) {
            self.typeahead(text);
        } else {
            self.insert_text(text, fx);
        }
    }

    /// Put text into whichever field has the keyboard, then do what an edit does.
    fn insert_text(&mut self, text: &str, fx: &mut Vec<Effect>) {
        let changed_filter = match &mut self.mode {
            Mode::Browse => None,
            Mode::EditPath(field) => {
                field.insert(text);
                None
            }
            Mode::Filter(field) => {
                field.insert(text);
                Some(field.text().to_string())
            }
            Mode::Palette(p) => {
                p.field.insert(text);
                p.search();
                None
            }
            Mode::Rename(r) => {
                r.field.insert(text);
                None
            }
            // A menu takes no text, and neither does a drag.
            Mode::Menu(_) | Mode::Drag(_) => None,
        };
        if let Some(filter) = changed_filter {
            self.set_filter(filter, fx);
        }
    }

    /// Typing in the list jumps to the first name starting with what was typed.
    /// Pressing one letter repeatedly cycles through the names starting with it.
    fn typeahead(&mut self, text: &str) {
        let len = self.model.len();
        if len == 0 || text.chars().all(char::is_control) {
            return;
        }
        if self.now_ms - self.typed_at > TYPEAHEAD_RESET_MS {
            self.typed.clear();
        }
        self.typed_at = self.now_ms;
        self.typed.push_str(&text.to_lowercase());

        let mut chars = self.typed.chars();
        let first = chars.next();
        let repeated = first.is_some_and(|f| chars.all(|c| c == f));
        let (needle, start) = match (repeated, first, self.selection.lead()) {
            (true, Some(f), Some(lead)) => (f.to_string(), lead + 1),
            (true, Some(f), None) => (f.to_string(), 0),
            _ => (self.typed.clone(), self.selection.lead().unwrap_or(0)),
        };
        let found = (0..len)
            .map(|k| (start + k) % len)
            .find(|&pos| self.model.row(pos).is_some_and(|r| prefix_matches(&r.name, &needle)));
        if let Some(pos) = found {
            self.selection.resize(len);
            self.selection.select_only(pos);
            self.ensure_visible(pos);
        }
    }

    // ---- pointer ---------------------------------------------------------

    fn on_pointer_move(&mut self, pos: Point, hits: &HitMap) {
        self.pointer = Some(pos);
        // The pointer and the arrow keys move the same highlight, so a menu
        // never shows two. Over an entry that cannot be chosen there is none.
        if matches!(self.mode, Mode::Menu(_)) {
            let over = match hits.at(pos) {
                Some(Hit::MenuItem(i)) => Some(i),
                _ => None,
            };
            let over = over.filter(|&i| match &self.mode {
                Mode::Menu(menu) => menu.items.get(i).is_some_and(|item| self.can(item.command)),
                _ => false,
            });
            if let Mode::Menu(menu) = &mut self.mode {
                menu.highlight = over;
            }
        }
        if let Some(grab) = self.dragging_thumb {
            self.scroll = self.metrics().scroll_for_thumb(pos.y - grab, self.model.len());
            self.clamp_scroll();
        }
        // A press on a row that has now moved far enough is a drag.
        let far = |press: &Press| (pos.x - press.at.x).abs() > DRAG_SLOP || (pos.y - press.at.y).abs() > DRAG_SLOP;
        if let Some(press) = self.press.filter(far) {
            self.press = None;
            self.begin_drag(press.since_ms);
        }
    }

    fn on_pointer_down(
        &mut self,
        pos: Point,
        button: PointerButton,
        mods: Mods,
        hits: &HitMap,
        fx: &mut Vec<Effect>,
    ) {
        self.pointer = Some(pos);
        self.mods = mods;
        // A button going down ends whatever an earlier press was waiting for.
        self.press = None;
        match button {
            PointerButton::Back => return self.exec(Command::GoBack, fx),
            PointerButton::Forward => return self.exec(Command::GoForward, fx),
            PointerButton::Middle => return,
            PointerButton::Primary | PointerButton::Secondary => {}
        }
        let hit = hits.at(pos);

        // A click outside whatever has the keyboard takes the keyboard away first.
        match (&self.mode, hit) {
            (Mode::Menu(_), Some(Hit::MenuItem(i))) => {
                // Either button chooses, as in any menu on Windows.
                return self.choose_from_menu(i, fx);
            }
            (Mode::Menu(_), Some(Hit::MenuPanel)) => return,
            // Another button during a drag lets go of it, where it was, and
            // does nothing else. So does a press that follows a drag whose
            // release was never reported.
            (Mode::Drag(_), _) => {
                self.mode = Mode::Browse;
                return;
            }
            (Mode::Menu(_), _) => {
                // A click outside the menu closes it, and is then a click on
                // whatever is there, as on Windows: on another row it selects
                // that row, and with the other button it asks for that row's
                // menu.
                self.mode = Mode::Browse;
            }
            (Mode::Palette(_), Some(Hit::PaletteItem(_) | Hit::PalettePanel)) => {}
            (Mode::Palette(_), _) => {
                // Dismissing the palette is all this click does.
                self.mode = Mode::Browse;
                return;
            }
            (Mode::EditPath(_), Some(Hit::PathBar)) | (Mode::Filter(_), Some(Hit::FilterBox)) => {
                return;
            }
            (Mode::Rename(_), Some(Hit::RenameBox)) => return,
            // Clicking away from a name being typed keeps it, as Explorer
            // does, and that is all the click does.
            (Mode::Rename(_), _) => {
                self.commit_rename(fx);
                return;
            }
            // Leaving the filter box keeps the filter; leaving the address bar
            // abandons the edit.
            (Mode::EditPath(_) | Mode::Filter(_), _) => self.mode = Mode::Browse,
            (Mode::Browse, _) => {}
        }
        if button == PointerButton::Secondary {
            return self.right_click(pos, hit);
        }
        let Some(hit) = hit else {
            return;
        };

        match hit {
            Hit::Row(i) => self.click_row(i, pos, mods, fx),
            Hit::Header(key) => self.exec(Command::Sort(key), fx),
            Hit::Crumb(i) => {
                if let Some(path) = self.crumbs.get(i).map(|c| c.path.clone()) {
                    self.navigate(path, fx);
                }
            }
            Hit::Place(i) => {
                if let Some(path) = self.places.get(i).map(|p| p.path.clone()) {
                    self.navigate(path, fx);
                }
            }
            Hit::Button(cmd) => self.exec(cmd, fx),
            Hit::PathBar => self.exec(Command::EditPath, fx),
            Hit::FilterBox => self.exec(Command::Filter, fx),
            // Only on screen while a name is being typed, and handled above.
            Hit::RenameBox => {}
            Hit::ScrollThumb => {
                if let Some(thumb) = self.metrics().thumb(self.model.len(), self.scroll) {
                    self.dragging_thumb = Some(pos.y - thumb.y);
                }
            }
            Hit::ScrollTrack => {
                let m = self.metrics();
                if let Some(thumb) = m.thumb(self.model.len(), self.scroll) {
                    let page = f64::from(m.rows.h);
                    self.scroll += if pos.y < thumb.y { -page } else { page };
                    self.clamp_scroll();
                }
            }
            Hit::PaletteItem(i) => {
                let cmd = match &self.mode {
                    Mode::Palette(p) => p.rows.get(i).map(|r| r.command),
                    _ => None,
                };
                self.mode = Mode::Browse;
                if let Some(cmd) = cmd {
                    self.exec(cmd, fx);
                }
            }
            Hit::PalettePanel | Hit::Backdrop => {}
            // Only on screen while a menu is open, and handled above.
            Hit::MenuItem(_) | Hit::MenuPanel => {}
        }
    }

    /// A right-click opens a menu about what was pointed at.
    ///
    /// On a row that is not selected, the row becomes the selection, as in
    /// Explorer. On one that is, the selection stays and the menu is about all
    /// of it, with the row pointed at as the one that would be renamed or
    /// opened. On the empty part of the list the menu is about the folder, and
    /// nothing stays selected under it. Anywhere else there is no menu yet.
    ///
    /// A list that fills the window has no empty part. That is why the menu of
    /// a row ends with what the folder needs most (see `ROW_MENU`).
    fn right_click(&mut self, pos: Point, hit: Option<Hit>) {
        match hit {
            Some(Hit::Row(i)) => {
                self.selection.resize(self.model.len());
                if self.selection.contains(i) {
                    self.selection.focus(i);
                } else {
                    self.selection.select_only(i);
                }
                // The folder's name as the address bar has it.
                let here = self.crumbs.last().map_or_else(String::new, |c| c.label.clone());
                self.mode = Mode::Menu(MenuState::new(pos, ROW_MENU, Some(&here)));
            }
            None if self.metrics().rows.contains(pos) => {
                self.selection.clear();
                self.mode = Mode::Menu(MenuState::new(pos, FOLDER_MENU, None));
            }
            _ => {}
        }
    }

    /// Explorer's rules: a plain click selects one row, Ctrl toggles, Shift extends
    /// from the anchor, and a second plain click on the same row opens it.
    fn click_row(&mut self, row: usize, pos: Point, mods: Mods, fx: &mut Vec<Effect>) {
        self.selection.resize(self.model.len());
        let now = self.now_ms;
        let double = !mods.ctrl
            && !mods.shift
            && self.last_click.is_some_and(|(r, at, p)| {
                r == row
                    && now - at <= DOUBLE_CLICK_MS
                    && (p.x - pos.x).abs() <= DOUBLE_CLICK_SLOP
                    && (p.y - pos.y).abs() <= DOUBLE_CLICK_SLOP
            });
        if double {
            self.last_click = None;
            self.selection.select_only(row);
            self.activate(row, fx);
            return;
        }
        let mut at_release = AtRelease::Nothing;
        if mods.shift {
            self.selection.extend_to(row);
        } else if mods.ctrl {
            if self.selection.contains(row) {
                // It leaves the selection when the button comes up, not now:
                // held and moved, this is a drag of everything selected.
                self.selection.focus(row);
                at_release = AtRelease::Unselect;
            } else {
                self.selection.toggle(row);
            }
        } else if self.selection.contains(row) && self.selection.count() > 1 {
            // One of several. The others stay selected while the button is
            // down, so that all of them can be dragged, and go when it comes
            // up without having moved.
            self.selection.focus(row);
            at_release = AtRelease::SelectOnly;
        } else {
            self.selection.select_only(row);
        }
        self.last_click = Some((row, now, pos));
        // A press on a row that is selected may be the beginning of a drag.
        if self.selection.contains(row) {
            self.press = Some(Press { at: pos, row, at_release, since_ms: now });
        }
    }

    // ---- housekeeping ----------------------------------------------------

    fn tick(&mut self, now_ms: i64) {
        let elapsed = now_ms - self.now_ms;
        self.now_ms = now_ms;
        let expired = self.status.as_ref().is_some_and(|s| now_ms - s.at_ms > status_ttl(s.level));
        if expired {
            self.status = None;
        }
        if let Some(direction) = self.drag_scroll() {
            let ms = elapsed.clamp(0, DRAG_SCROLL_MAX_STEP_MS) as f64;
            self.scroll += direction * DRAG_SCROLL_PER_MS * ms;
            self.clamp_scroll();
        }
    }

    fn say(&mut self, level: Level, text: String) {
        self.status = Some(Status { level, text, at_ms: self.now_ms });
    }

    fn clamp_scroll(&mut self) {
        let max = self.metrics().max_scroll(self.model.len());
        self.scroll = self.scroll.clamp(0.0, max);
    }

    fn ensure_visible(&mut self, pos: usize) {
        let m = self.metrics();
        let top = pos as f64 * f64::from(ROW_H);
        let bottom = top + f64::from(ROW_H);
        let view = f64::from(m.rows.h);
        if top < self.scroll {
            self.scroll = top;
        } else if bottom > self.scroll + view {
            self.scroll = bottom - view;
        }
        self.clamp_scroll();
    }

    /// Rebuild the status-bar strings. Called after anything that could change
    /// them, never from the paint path.
    ///
    /// The counts are of what is listed. What the folder holds and does not
    /// list is said after them, as so many hidden: a count of nine folders over
    /// a list of nine folders, where there used to be one of twenty-nine.
    fn refresh_summaries(&mut self) {
        let l = self.model.listed();
        let mut s = format!(
            "{} {} \u{00B7} {} {} \u{00B7} {}",
            l.dirs,
            if l.dirs == 1 { "folder" } else { "folders" },
            l.files,
            if l.files == 1 { "file" } else { "files" },
            format_size(l.bytes)
        );
        // Left out for being hidden. A filter does not look among these either.
        let hidden = if self.model.show_hidden { 0 } else { self.model.data.totals.hidden };
        if !self.model.filter.is_empty() {
            let shown = self.model.len();
            let among = self.model.data.entries.len() - hidden;
            s.push_str(&format!(" \u{00B7} {shown} of {among} match"));
        }
        if hidden > 0 {
            s.push_str(&format!(" \u{00B7} {hidden} hidden"));
        }
        if self.pending_order.is_some() {
            s.push_str(" \u{00B7} sorting\u{2026}");
        }
        if s != self.summary {
            self.summary = s;
        }

        let n = self.selection.count();
        let sel = if n == 0 {
            String::new()
        } else {
            // One pass, over the selection rather than over the listing.
            let (mut bytes, mut dirs) = (0u64, false);
            for entry in self.selection.iter().filter_map(|i| self.model.entry(i)) {
                dirs |= entry.is_dir();
                bytes = bytes.saturating_add(entry.size.unwrap_or(0));
            }
            // A selection containing folders has no honest total: their contents
            // have not been measured.
            if dirs {
                format!("{n} selected")
            } else {
                format!("{n} selected \u{00B7} {}", format_size(bytes))
            }
        };
        if sel != self.selection_summary {
            self.selection_summary = sel;
        }
    }

    /// The state as text: stable, line-oriented, and free of anything that varies
    /// between runs. Tests compare it; `--dump` prints it.
    pub fn snapshot(&self) -> String {
        let mut s = String::new();
        s.push_str(&format!("dir: {}\n", self.dir().display()));
        s.push_str(&match &self.load {
            Load::Idle => "load: idle\n".to_string(),
            Load::Loading { dir, .. } => format!("load: loading {}\n", dir.display()),
            Load::Failed { dir, error } => format!("load: failed {} ({error})\n", dir.display()),
        });
        let sort = self.model.sort;
        s.push_str(&format!(
            "rows: {} of {} | sort: {} {} | filter: {:?} | hidden: {}\n",
            self.model.len(),
            self.model.data.entries.len(),
            sort.key.label(),
            if sort.asc { "asc" } else { "desc" },
            self.model.filter,
            if self.model.show_hidden { "shown" } else { "not shown" },
        ));
        let picked: Vec<String> = self.selection.iter().map(|i| i.to_string()).collect();
        s.push_str(&format!(
            "selection: {} [{}] lead {:?} anchor {:?}\n",
            self.selection.count(),
            picked.join(","),
            self.selection.lead(),
            self.selection.anchor(),
        ));
        s.push_str(&match &self.mode {
            Mode::Browse => "mode: browse\n".to_string(),
            Mode::EditPath(f) => format!("mode: path {:?}\n", f.text()),
            Mode::Filter(f) => format!("mode: filter {:?}\n", f.text()),
            Mode::Palette(p) => {
                format!("mode: palette {:?} ({} results)\n", p.field.text(), p.rows.len())
            }
            Mode::Rename(r) => format!("mode: rename {:?} as {:?}\n", r.name, r.field.text()),
            Mode::Menu(m) => format!("mode: menu at {},{} ({} entries)\n", m.at.0, m.at.1, m.items.len()),
            Mode::Drag(d) => format!("mode: drag {:?} ({} dragged)\n", d.subject, d.sources.len()),
        });
        if let Some(activity) = &self.activity {
            s.push_str(&format!("activity: {}\n", activity.text));
        }
        s.push_str(&format!("history: back {} forward {}\n", self.back.len(), self.forward.len()));
        s.push_str(&format!("scroll: {:.0}\n", self.scroll));
        s.push_str(&match &self.status {
            None => "status: none\n".to_string(),
            Some(st) => format!("status: {:?} {:?}\n", st.level, st.text),
        });
        s.push_str(&format!("summary: {}", self.summary));
        if !self.selection_summary.is_empty() {
            s.push_str(&format!(" | {}", self.selection_summary));
        }
        s.push('\n');
        s
    }
}

/// One failure, short enough for the status bar: the name, not the path, and
/// a long name shortened. The log gets the whole of it.
fn brief(e: &OpError) -> String {
    match e.path() {
        Some(path) => format!("{}: {}", paths::name_for_message(path), e.reason()),
        None => e.to_string(),
    }
}

/// What to say when a copy or a move has ended, and how loudly.
///
/// `into` is the name of the folder it all went to, when that folder was
/// chosen by dropping things on it: they have left the screen, and the
/// message is the only thing that says where to.
fn transfer_summary(moved: bool, asked: usize, out: &Outcome, into: Option<&str>) -> (Level, String) {
    let (did, verb, done_word) = if moved { ("Moved", "move", "moved") } else { ("Copied", "copy", "copied") };
    let done = out.created.len();
    let only = out.created.first().filter(|_| done == 1).map(|p| leaf(p));
    let mut text = if out.cancelled {
        format!("Stopped: {done} of {asked} {done_word}")
    } else if done == 0 && out.failed > 0 {
        format!("Could not {verb}")
    } else if done == 0 {
        format!("Nothing to {verb}")
    } else {
        let what = how_many(done, only.as_deref());
        match into {
            Some(folder) => format!("{did} {what} to {folder}"),
            None => format!("{did} {what}"),
        }
    };
    if out.renamed > 0 {
        text.push_str(&format!(" \u{00B7} {} renamed to keep both", out.renamed));
    }
    if out.untouched > 0 {
        text.push_str(&format!(" \u{00B7} {} already here", out.untouched));
    }
    if let Some(first) = out.failures.first() {
        text.push_str(&format!(" \u{00B7} {}", brief(first)));
        if out.failed > 1 {
            text.push_str(&format!(" (and {} more)", out.failed - 1));
        }
    }
    let level = if out.failed > 0 {
        Level::Error
    } else if out.cancelled {
        Level::Warn
    } else {
        Level::Info
    };
    (level, text)
}

fn list_motion(key: Key) -> Option<Motion> {
    match key {
        Key::Up => Some(Motion::Up),
        Key::Down => Some(Motion::Down),
        Key::PageUp => Some(Motion::PageUp),
        Key::PageDown => Some(Motion::PageDown),
        _ => None,
    }
}
