//! The loop that joins the pieces.
//!
//! [`App`] decides and never acts: anything that touches the world leaves it as
//! an [`Effect`]. A [`Backend`] acts and never decides: it carries effects out
//! somewhere off the calling thread and reports back with [`Event`]s. The
//! [`Driver`] is the wire between them, and the only thing a window layer has to
//! hold:
//!
//! ```text
//!   each frame:   pump()        finished work  ──▶ App
//!                 input(..)     keys, pointer  ──▶ App ──▶ effects ──▶ backends
//!                 frame(..)     App ──▶ Scene  (and the hit map for next time)
//! ```
//!
//! Two properties are enforced here rather than hoped for:
//!
//! * **Nothing is dropped.** An effect no backend claims is answered at once with
//!   the typed failure for its kind, so the user is told and the state settles.
//! * **Nothing spins.** Each call does a bounded amount of work. A backend that
//!   never runs dry, or a chain of failures that keeps producing effects, costs a
//!   frame at a time instead of hanging the window.

use crate::command::Command;
use crate::input::InputEvent;
use crate::layout::{self, Frame};
use crate::ops::{OpError, Outcome};
use crate::ports::{ClipboardError, ScanError, ShellError, TrashError, WatchError};
use crate::scene::{Cursor, Hit, HitMap, Scene, TextMeasure};
use crate::state::{App, Config, Effect, Event, Mode};
use crate::theme::Theme;
use std::collections::VecDeque;
use std::io;
use std::sync::Arc;

/// Called by a backend, from whichever thread finished the work, after a result
/// has been queued — so the window can be woken to collect it.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Something that carries effects out. Implementations run the work elsewhere —
/// a worker thread, usually — so that neither method ever waits.
pub trait Backend {
    /// A short name for diagnostics: `"fs"`, `"shell"`.
    fn name(&self) -> &'static str;

    /// Start `effect` if it is of a kind this backend performs. Any other effect
    /// is handed back untouched for the next backend to consider.
    fn submit(&mut self, effect: Effect) -> Option<Effect>;

    /// The next finished result, if one is waiting.
    fn poll(&mut self) -> Option<Event>;
}

/// The most events one [`Driver::pump`] feeds to the application.
pub const MAX_EVENTS_PER_PUMP: usize = 256;
/// The most effects one call routes before leaving the rest for the next.
pub const MAX_EFFECTS_PER_CALL: usize = 256;

/// What a call to [`Driver::pump`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pumped {
    /// Events delivered to the application.
    pub events: usize,
    /// Whether work was left over. The window should draw another frame soon.
    pub more: bool,
}

pub struct Driver {
    app: App,
    backends: Vec<Box<dyn Backend>>,
    /// Effects not yet routed. Empty between calls unless a budget was hit.
    pending: VecDeque<Effect>,
    hits: HitMap,
    quit: bool,
}

impl Driver {
    /// Start the application and route its first effects (the initial listing).
    /// Backends are offered each effect in the order given.
    pub fn new(cfg: Config, backends: Vec<Box<dyn Backend>>) -> Driver {
        let (app, fx) = App::new(cfg);
        let mut driver =
            Driver { app, backends, pending: VecDeque::new(), hits: HitMap::default(), quit: false };
        driver.route(fx);
        driver
    }

    pub fn app(&self) -> &App {
        &self.app
    }

    /// The hit map of the frame most recently laid out.
    pub fn hits(&self) -> &HitMap {
        &self.hits
    }

    /// Whether the application has asked to close.
    pub fn quit_requested(&self) -> bool {
        self.quit
    }

    /// The pointer shape for where the pointer is now.
    ///
    /// During a drag it says whether what is being dragged can be let go of
    /// here, and nothing else: over the address bar it is not an I-beam.
    pub fn cursor(&self) -> Cursor {
        let hit = self.app.pointer().and_then(|p| self.hits.at(p));
        if matches!(self.app.mode(), Mode::Drag(_)) {
            return if self.app.drop_target(hit).is_some() { Cursor::Arrow } else { Cursor::NoDrop };
        }
        hit.map_or(Cursor::Arrow, Hit::cursor)
    }

    /// The user did something. It is interpreted against the frame they saw.
    pub fn input(&mut self, ev: &InputEvent) {
        let fx = self.app.input(ev, &self.hits);
        self.route(fx);
    }

    /// Run a command exactly as its shortcut or button would.
    pub fn run(&mut self, cmd: Command) {
        let fx = self.app.run(cmd);
        self.route(fx);
    }

    /// Tell the application about something that happened outside any backend —
    /// the window layer reporting which renderer it ended up with, for instance.
    pub fn notify(&mut self, ev: Event) {
        let fx = self.app.event(ev);
        self.route(fx);
    }

    /// Feed finished work back in. Call once per frame, before input.
    pub fn pump(&mut self) -> Pumped {
        let mut events = 0;
        let mut budget_hit = false;
        loop {
            // One event from each backend per pass, so a backend with a long
            // queue cannot starve the others.
            let batch: Vec<Event> = self.backends.iter_mut().filter_map(|b| b.poll()).collect();
            if batch.is_empty() {
                break;
            }
            for ev in batch {
                events += 1;
                let fx = self.app.event(ev);
                self.route(fx);
            }
            if events >= MAX_EVENTS_PER_PUMP {
                budget_hit = true;
                break;
            }
        }
        // Effects left over from an earlier call get their turn even when no
        // backend had anything to say.
        if events == 0 {
            self.route(Vec::new());
        }
        Pumped { events, more: budget_hit || !self.pending.is_empty() }
    }

    /// Lay out a frame, and remember its hit map for the input that follows.
    pub fn frame<'a>(
        &'a mut self,
        theme: &Theme,
        measure: &mut dyn TextMeasure,
        frame: &Frame<'a>,
    ) -> Scene<'a> {
        let (scene, hits) = layout::build(&self.app, theme, measure, frame);
        self.hits = hits;
        scene
    }

    /// Offer effects to the backends; answer the ones nobody takes.
    fn route(&mut self, fx: Vec<Effect>) {
        self.pending.extend(fx);
        for _ in 0..MAX_EFFECTS_PER_CALL {
            let Some(effect) = self.pending.pop_front() else { return };
            let mut unclaimed = Some(effect);
            for backend in &mut self.backends {
                let Some(effect) = unclaimed.take() else { break };
                unclaimed = backend.submit(effect);
            }
            if let Some(effect) = unclaimed {
                match self.refuse(effect) {
                    // The answer may itself ask for something; that goes to the
                    // back of the queue, inside the same budget.
                    Refusal::Answer(ev) => {
                        let more = self.app.event(ev);
                        self.pending.extend(more);
                    }
                    Refusal::Quit => self.quit = true,
                    Refusal::Nothing => {}
                }
            }
        }
    }

    /// What to do about an effect no backend performs: report the failure for
    /// its kind, in all cases but two. Quitting is the driver's own to do; and
    /// a request to stop an operation that nothing is running has no answer
    /// to give, because the operation's own answer is the answer.
    fn refuse(&self, effect: Effect) -> Refusal {
        Refusal::Answer(match effect {
            Effect::Quit => return Refusal::Quit,
            Effect::StopOp { .. } => return Refusal::Nothing,
            Effect::FileOp { id, .. } => Event::OpDone { id, outcome: Outcome::refused(OpError::NotAttached) },
            Effect::Trash { id, .. } => Event::Trashed { id, result: Err(TrashError::NotAttached) },
            Effect::CopyFiles { paths, cut } => {
                Event::FilesCopied { count: paths.len(), cut, result: Err(ClipboardError::NotAttached) }
            }
            Effect::ReadClipboardFiles => Event::ClipboardFiles(Err(ClipboardError::NotAttached)),
            Effect::ForgetCut { .. } => Event::CutForgotten(Err(ClipboardError::NotAttached)),
            Effect::Load { generation, dir, .. } => {
                let error = ScanError::Io {
                    path: dir.clone(),
                    kind: io::ErrorKind::Unsupported,
                    message: "no backend that lists folders is attached".to_string(),
                };
                Event::Loaded { generation, dir, result: Err(error) }
            }
            Effect::Reorder { .. } => Event::WorkerFailed {
                task: "sorting",
                message: "no backend that sorts listings is attached".to_string(),
            },
            Effect::Shell { verb, path } => {
                Event::ShellDone { verb, path, result: Err(ShellError::NotAttached) }
            }
            Effect::CopyText(_) => Event::Copied(Err(ClipboardError::NotAttached)),
            Effect::ReadClipboard => Event::Clipboard(Err(ClipboardError::NotAttached)),
            Effect::Watch { dir } => Event::WatchFailed { dir, error: WatchError::NotAttached },
        })
    }
}

/// What the driver does with an effect nobody took.
enum Refusal {
    Answer(Event),
    Quit,
    Nothing,
}

impl std::fmt::Debug for Driver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.backends.iter().map(|b| b.name()).collect();
        f.debug_struct("Driver")
            .field("backends", &names)
            .field("pending", &self.pending.len())
            .field("quit", &self.quit)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::Metadata;
    use crate::state::Level;
    use std::path::PathBuf;

    fn bare() -> Driver {
        Driver::new(
            Config {
                start: PathBuf::from("/w"),
                places: Vec::new(),
                meta: Metadata::default(),
                now_ms: 0,
                size: (800.0, 600.0),
            },
            Vec::new(),
        )
    }

    #[test]
    fn more_effects_than_one_call_may_route_wait_for_the_next_call() {
        // The reducer never produces this many effects at once, so the backlog is
        // planted directly: the point is what the driver does when it has one.
        let mut d = bare();
        let extra = 44;
        for i in 0..MAX_EFFECTS_PER_CALL + extra {
            d.pending.push_back(Effect::CopyText(format!("text {i}")));
        }
        d.route(Vec::new());
        assert_eq!(d.pending.len(), extra, "one call stops at its budget");

        let pumped = d.pump();
        assert_eq!(pumped, Pumped { events: 0, more: false }, "the next call finishes the job");
        assert!(d.pending.is_empty());
        // Every one of them was answered, not discarded: with no backend
        // attached, each copy is reported as a failure.
        let failures = d.app().log().iter().filter(|r| r.kind == "error").count();
        assert!(failures > 0);
        assert_eq!(d.app().status().map(|s| s.level), Some(Level::Error));
    }

    #[test]
    fn a_backlog_is_reported_so_the_window_knows_to_come_back() {
        let mut d = bare();
        for _ in 0..MAX_EFFECTS_PER_CALL * 2 + 1 {
            d.pending.push_back(Effect::ReadClipboard);
        }
        assert_eq!(d.pump(), Pumped { events: 0, more: true });
        assert_eq!(d.pump(), Pumped { events: 0, more: true });
        assert_eq!(d.pump(), Pumped { events: 0, more: false });
    }

    #[test]
    fn every_refusal_settles_without_asking_for_more() {
        // The property the budget is a backstop for: the application never
        // answers a failure by issuing a new effect, so refusals cannot chain.
        use crate::ports::ShellVerb;
        use crate::view::{ListingData, Sort};

        let mut d = bare();
        let data = Arc::new(ListingData::build(
            crate::entry::Listing { dir: PathBuf::from("/w"), entries: Vec::new(), unreadable: 0 },
            &Metadata::default(),
            0,
        ));
        let effects = [
            Effect::Load {
                generation: 99,
                dir: PathBuf::from("/x"),
                meta: Arc::new(Metadata::default()),
                now_ms: 0,
                sort: Sort::default(),
                filter: String::new(),
                show_hidden: false,
            },
            Effect::Reorder {
                generation: 99,
                data,
                sort: Sort::default(),
                filter: String::new(),
                show_hidden: false,
            },
            Effect::Shell { verb: ShellVerb::Open, path: PathBuf::from("/x/y") },
            Effect::Shell { verb: ShellVerb::Reveal, path: PathBuf::from("/x/y") },
            Effect::CopyText("x".to_string()),
            Effect::ReadClipboard,
            Effect::FileOp {
                id: 7,
                request: crate::ops::Request::NewFolder { dir: PathBuf::from("/x"), name: "n".to_string() },
            },
            Effect::Trash { id: 8, paths: vec![PathBuf::from("/x/y")] },
            Effect::CopyFiles { paths: vec![PathBuf::from("/x/y")], cut: true },
            Effect::ReadClipboardFiles,
            Effect::ForgetCut { paths: vec![PathBuf::from("/w/a")] },
            Effect::Watch { dir: PathBuf::from("/x") },
        ];
        for effect in effects {
            let label = format!("{effect:?}");
            let Refusal::Answer(event) = d.refuse(effect) else {
                panic!("{label} must be answered");
            };
            let follow_up = d.app.event(event);
            assert!(follow_up.is_empty(), "{label} was answered with {follow_up:?}");
        }
        assert!(matches!(d.refuse(Effect::Quit), Refusal::Quit), "quitting is handled, not refused");
        // Its answer is the answer of the operation it was about.
        assert!(matches!(d.refuse(Effect::StopOp { id: 7 }), Refusal::Nothing));
    }
}
