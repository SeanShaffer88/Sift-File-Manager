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
use crate::paths;
use crate::ports::{ClipboardError, ScanError, ShellError, ShellVerb};
use crate::scene::{Hit, HitMap};
use crate::selection::Selection;
use crate::textfield::TextField;
use crate::view::{format_size, prefix_matches, ListingData, Model, Sort};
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
        show_hidden: bool,
    },
    /// Re-sort and re-filter a large listing. Answered by [`Event::Reordered`].
    Reorder { generation: u64, data: Arc<ListingData>, sort: Sort, filter: String, show_hidden: bool },
    /// Ask the operating system's shell to act on a path.
    Shell { verb: ShellVerb, path: PathBuf },
    CopyText(String),
    /// Fetch the clipboard's text. Answered by [`Event::Clipboard`].
    ReadClipboard,
    Quit,
}

/// Work that finished.
#[derive(Debug, PartialEq)]
pub enum Event {
    Loaded { generation: u64, dir: PathBuf, result: Result<Box<Model>, ScanError> },
    Reordered { generation: u64, order: Vec<u32>, sort: Sort, filter: String, show_hidden: bool },
    ShellDone { verb: ShellVerb, path: PathBuf, result: Result<(), ShellError> },
    Clipboard(Result<String, ClipboardError>),
    Copied(Result<(), ClipboardError>),
    /// The window layer saying what it is drawing with, once it knows.
    Backend { label: String },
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
    Reload { lead: Option<String>, scroll: f64 },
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
        if !matches!(self.mode, Mode::Browse) {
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
        due
    }

    /// Whether a command would do anything right now. Toolbar buttons dim on it.
    pub fn can(&self, cmd: Command) -> bool {
        match cmd {
            Command::GoBack => !self.back.is_empty(),
            Command::GoForward => !self.forward.is_empty(),
            Command::GoUp => self.dir().parent().is_some(),
            Command::Open => self.lead_entry().is_some(),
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
            }
            InputEvent::Key { key, mods, .. } => self.on_key(*key, *mods, &mut fx),
            InputEvent::Text(s) => self.on_text(s, &mut fx),
            // Pasting only means something to a text field. In the list it would
            // mean "paste files", which Sift does not do yet, so it does nothing
            // rather than something surprising.
            InputEvent::Paste(s) => self.insert_text(s, &mut fx),
            InputEvent::PointerMove { pos } => self.on_pointer_move(*pos),
            InputEvent::PointerDown { pos, button, mods } => {
                self.on_pointer_down(*pos, *button, *mods, hits, &mut fx);
            }
            InputEvent::PointerUp { button, .. } => {
                if *button == PointerButton::Primary {
                    self.dragging_thumb = None;
                }
            }
            InputEvent::PointerLeave => self.pointer = None,
            InputEvent::Wheel { dy } => {
                if !matches!(self.mode, Mode::Palette(_)) {
                    self.scroll -= f64::from(*dy);
                    self.clamp_scroll();
                }
            }
        }
        // Only the events that can change the listing or the selection pay for
        // rebuilding the status text. A tick arrives every frame and must not.
        if matches!(
            ev,
            InputEvent::Key { .. } | InputEvent::Text(_) | InputEvent::Paste(_) | InputEvent::PointerDown { .. }
        ) {
            self.refresh_summaries();
        }
        fx
    }

    /// Run a command by name, exactly as its shortcut or button would.
    pub fn run(&mut self, cmd: Command) -> Vec<Effect> {
        let mut fx = Vec::new();
        self.exec(cmd, &mut fx);
        self.refresh_summaries();
        fx
    }

    /// Work finished somewhere else.
    pub fn event(&mut self, ev: Event) -> Vec<Effect> {
        let mut fx = Vec::new();
        match ev {
            Event::Loaded { generation, dir, result } => self.on_loaded(generation, dir, result),
            Event::Reordered { generation, order, sort, filter, show_hidden } => {
                let wanted = self.pending_order.as_ref().is_some_and(|p| p.generation == generation);
                if wanted {
                    let old = self.model.order().to_vec();
                    self.model.install_order(order, sort, &filter, show_hidden);
                    self.pending_order = None;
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
            Event::Backend { label } => {
                self.log.push(self.now_ms, "backend", label.clone());
                self.backend = label;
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
            Command::Reveal => fx.push(Effect::Shell { verb: ShellVerb::Reveal, path: self.target_path() }),
            Command::CopyPath => {
                fx.push(Effect::CopyText(self.target_path().to_string_lossy().into_owned()));
            }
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

    /// Escape, one layer at a time: an open panel, then a filter, then a selection,
    /// then a load in progress.
    fn cancel(&mut self, fx: &mut Vec<Effect>) {
        match self.mode {
            Mode::Palette(_) | Mode::EditPath(_) => self.mode = Mode::Browse,
            Mode::Filter(_) => {
                self.mode = Mode::Browse;
                self.set_filter(String::new(), fx);
            }
            Mode::Browse => {
                if !self.filter().is_empty() {
                    self.set_filter(String::new(), fx);
                } else if self.selection.count() > 0 {
                    self.selection.clear();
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
        let intent = Intent::Reload { lead: self.lead_name(), scroll: self.scroll };
        self.begin_load(self.dir().to_path_buf(), intent, fx);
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
        self.generation += 1;
        let generation = self.generation;
        self.log.push(self.now_ms, "navigate", format!("{} (request {generation})", dir.display()));
        self.pending_load = Some(PendingLoad { generation, intent });
        self.load = Load::Loading { dir: dir.clone(), since_ms: self.now_ms };
        self.mode = Mode::Browse;
        fx.push(Effect::Load {
            generation,
            dir,
            meta: Arc::clone(&self.meta),
            now_ms: self.now_ms,
            sort: self.sort(),
            show_hidden: self.show_hidden(),
        });
    }

    fn on_loaded(&mut self, generation: u64, dir: PathBuf, result: Result<Box<Model>, ScanError>) {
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

        let here = Visit { dir: self.dir().to_path_buf(), scroll: self.scroll, lead: self.lead_name() };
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
            Intent::Reload { lead, scroll } => (lead, scroll),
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
        self.typed.clear();
        self.last_click = None;
        self.dragging_thumb = None;
        let unreadable = self.model.data.unreadable;
        self.log.push(
            self.now_ms,
            "loaded",
            format!("{} ({} entries)", self.dir().display(), self.model.data.entries.len()),
        );
        if unreadable > 0 {
            self.say(Level::Warn, format!("{unreadable} items here could not be read"));
        } else if matches!(self.status, Some(Status { level: Level::Error, .. })) {
            // The error on screen was about getting somewhere; we have arrived.
            self.status = None;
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
        self.clamp_scroll();
        if let Some(lead) = self.selection.lead() {
            self.ensure_visible(lead);
        }
    }

    // ---- keyboard --------------------------------------------------------

    fn on_key(&mut self, key: Key, mods: Mods, fx: &mut Vec<Effect>) {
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
        }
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

    fn on_pointer_move(&mut self, pos: Point) {
        self.pointer = Some(pos);
        if let Some(grab) = self.dragging_thumb {
            self.scroll = self.metrics().scroll_for_thumb(pos.y - grab, self.model.len());
            self.clamp_scroll();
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
        match button {
            PointerButton::Back => return self.exec(Command::GoBack, fx),
            PointerButton::Forward => return self.exec(Command::GoForward, fx),
            PointerButton::Middle => return,
            PointerButton::Primary | PointerButton::Secondary => {}
        }
        let hit = hits.at(pos);

        // A click outside whatever has the keyboard takes the keyboard away first.
        match (&self.mode, hit) {
            (Mode::Palette(_), Some(Hit::PaletteItem(_) | Hit::PalettePanel)) => {}
            (Mode::Palette(_), _) => {
                // Dismissing the palette is all this click does.
                self.mode = Mode::Browse;
                return;
            }
            (Mode::EditPath(_), Some(Hit::PathBar)) | (Mode::Filter(_), Some(Hit::FilterBox)) => {
                return;
            }
            // Leaving the filter box keeps the filter; leaving the address bar
            // abandons the edit.
            (Mode::EditPath(_) | Mode::Filter(_), _) => self.mode = Mode::Browse,
            (Mode::Browse, _) => {}
        }
        let Some(hit) = hit else {
            return;
        };

        if button == PointerButton::Secondary {
            // No context menu yet. A right-click still focuses the row, so the
            // keyboard commands act on what was pointed at.
            if let Hit::Row(i) = hit {
                self.selection.resize(self.model.len());
                if !self.selection.contains(i) {
                    self.selection.select_only(i);
                }
            }
            return;
        }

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
        if mods.shift {
            self.selection.extend_to(row);
        } else if mods.ctrl {
            self.selection.toggle(row);
        } else {
            self.selection.select_only(row);
        }
        self.last_click = Some((row, now, pos));
    }

    // ---- housekeeping ----------------------------------------------------

    fn tick(&mut self, now_ms: i64) {
        self.now_ms = now_ms;
        let expired = self.status.as_ref().is_some_and(|s| now_ms - s.at_ms > status_ttl(s.level));
        if expired {
            self.status = None;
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
    fn refresh_summaries(&mut self) {
        let t = self.model.data.totals;
        let mut s = format!(
            "{} {} \u{00B7} {} {} \u{00B7} {}",
            t.dirs,
            if t.dirs == 1 { "folder" } else { "folders" },
            t.files,
            if t.files == 1 { "file" } else { "files" },
            format_size(t.bytes)
        );
        let shown = self.model.len();
        let all = self.model.data.entries.len();
        if !self.model.filter.is_empty() {
            s.push_str(&format!(" \u{00B7} {shown} of {all} match"));
        } else if t.hidden > 0 && !self.model.show_hidden {
            s.push_str(&format!(" \u{00B7} {} hidden", t.hidden));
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
        });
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

fn list_motion(key: Key) -> Option<Motion> {
    match key {
        Key::Up => Some(Motion::Up),
        Key::Down => Some(Motion::Down),
        Key::PageUp => Some(Motion::PageUp),
        Key::PageDown => Some(Motion::PageDown),
        _ => None,
    }
}
