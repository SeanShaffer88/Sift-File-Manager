//! The file-operation backend: threads, progress, stopping and shutting down.
//!
//! What an operation does to the disk is tested in `ops.rs`. These tests are
//! about what is around it: that every operation answers exactly once under
//! its own number, that a request to stop reaches the one it names, that a
//! panic is an answer, and that dropping the backend stops what is running.
//!
//! A rename is a plain function, so the tests that need to hold an operation
//! at a known point do it with one that waits at a gate.

use sift_core::driver::{Backend, Wake};
use sift_core::meta::Metadata;
use sift_core::ops::{OpError, Outcome, Request, TransferKind};
use sift_core::ports::ShellVerb;
use sift_core::state::{Effect, Event};
use sift_core::view::Sort;
use sift_fs::ops::rename_checked;
use sift_fs::Operations;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(20);

/// A scratch directory that removes itself.
struct Tree(PathBuf);

impl Tree {
    fn new(tag: &str) -> Tree {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("sift-opsback-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch directory");
        Tree(dir)
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    fn file(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let p = self.at(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(&p, bytes).expect("write file");
        p
    }

    fn dir(&self, rel: &str) -> PathBuf {
        let p = self.at(rel);
        fs::create_dir_all(&p).expect("create directory");
        p
    }

    /// The names directly inside `rel`, sorted.
    fn names(&self, rel: &str) -> Vec<String> {
        let mut out: Vec<String> = fs::read_dir(self.at(rel))
            .expect("read scratch")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        out.sort();
        out
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wake_counter() -> (Arc<AtomicUsize>, Wake) {
    let count = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&count);
    (count, Arc::new(move || {
        c.fetch_add(1, Ordering::SeqCst);
    }))
}

fn quiet() -> Wake {
    Arc::new(|| {})
}

/// A place where a rename waits until it is let through.
struct Gate {
    state: Mutex<(usize, bool)>,
    changed: Condvar,
}

impl Gate {
    const fn new() -> Gate {
        Gate { state: Mutex::new((0, false)), changed: Condvar::new() }
    }

    /// Called by the rename: say it has arrived, then wait to be let through.
    fn pass(&self) {
        let mut state = self.state.lock().expect("gate");
        state.0 += 1;
        self.changed.notify_all();
        let deadline = Instant::now() + WAIT;
        while !state.1 {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "the gate was never opened");
            state = self.changed.wait_timeout(state, left).expect("gate").0;
        }
    }

    /// Wait until a rename is standing at the gate.
    fn arrived(&self) {
        let mut state = self.state.lock().expect("gate");
        let deadline = Instant::now() + WAIT;
        while state.0 == 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "the operation never reached its first rename");
            state = self.changed.wait_timeout(state, left).expect("gate").0;
        }
    }

    fn open(&self) {
        self.state.lock().expect("gate").1 = true;
        self.changed.notify_all();
    }
}

fn transfer(kind: TransferKind, sources: Vec<PathBuf>, dest: PathBuf) -> Request {
    Request::Transfer { kind, sources, dest }
}

/// Wait for operation `id` to answer; everything said before that is returned
/// with it.
fn finish(ops: &mut Operations, id: u64) -> (Vec<Event>, Outcome) {
    let mut before = Vec::new();
    loop {
        match ops.wait(WAIT) {
            Some(Event::OpDone { id: done, outcome }) if done == id => return (before, outcome),
            Some(other) => before.push(other),
            None => panic!("operation {id} did not answer; heard {before:?}"),
        }
    }
}

/// Three files in `from/`, and an empty `to/`.
fn three(tag: &str) -> (Tree, Vec<PathBuf>) {
    let t = Tree::new(tag);
    let sources = vec![t.file("from/a.txt", b"a"), t.file("from/b.txt", b"bb"), t.file("from/c.txt", b"ccc")];
    t.dir("to");
    (t, sources)
}

#[test]
fn an_operation_reports_as_it_goes_and_answers_exactly_once() {
    let (t, sources) = three("once");
    let (wakes, wake) = wake_counter();
    let mut ops = Operations::new(rename_checked, wake);
    assert_eq!(ops.name(), "ops");
    assert_eq!(ops.running(), 0);

    assert!(ops.submit(Effect::FileOp { id: 7, request: transfer(TransferKind::Copy, sources, t.at("to")) }).is_none());
    assert_eq!(ops.running(), 1);
    let (before, outcome) = finish(&mut ops, 7);

    assert_eq!((outcome.failed, outcome.cancelled), (0, false), "{:?}", outcome.failures);
    assert_eq!(outcome.created, vec![t.at("to/a.txt"), t.at("to/b.txt"), t.at("to/c.txt")]);
    assert_eq!(t.names("to"), ["a.txt", "b.txt", "c.txt"]);
    assert_eq!(t.names("from"), ["a.txt", "b.txt", "c.txt"], "a copy leaves the originals");

    // Everything before the answer was progress on this operation, never
    // going backwards, and the last of it says everything was done.
    assert!(!before.is_empty(), "there is always a first and a last report");
    let mut last = 0;
    for event in &before {
        let Event::OpProgress { id: 7, progress } = event else { panic!("unexpected {event:?}") };
        assert!(progress.items_done >= last);
        assert_eq!((progress.items_total, progress.bytes_total), (3, 6));
        last = progress.items_done;
    }
    assert_eq!(last, 3);
    assert!(wakes.load(Ordering::SeqCst) >= 2, "the window is woken for progress and for the answer");

    // And then it is over: nothing running, nothing more to hear.
    assert_eq!(ops.running(), 0);
    assert_eq!(ops.poll(), None);
    assert_eq!(ops.wait(Duration::from_millis(50)), None);
}

#[test]
fn effects_that_are_not_file_operations_are_handed_back() {
    let mut ops = Operations::new(rename_checked, quiet());
    let others = [
        Effect::Load {
            generation: 1,
            dir: PathBuf::from("/x"),
            meta: Arc::new(Metadata::default()),
            now_ms: 0,
            sort: Sort::default(),
            filter: String::new(),
            show_hidden: false,
        },
        Effect::Trash { id: 1, paths: vec![PathBuf::from("/x/a")] },
        Effect::CopyFiles { paths: vec![PathBuf::from("/x/a")], cut: false },
        Effect::ReadClipboardFiles,
        Effect::ForgetCut { paths: vec![PathBuf::from("/x/a")] },
        Effect::Shell { verb: ShellVerb::Open, path: PathBuf::from("/x/a") },
        Effect::CopyText("x".to_string()),
        Effect::ReadClipboard,
        Effect::Quit,
    ];
    for effect in others {
        assert_eq!(ops.submit(effect.clone()), Some(effect));
    }
    assert_eq!(ops.running(), 0);
    assert_eq!(ops.poll(), None);
}

#[test]
fn stopping_reaches_the_operation_it_names() {
    static GATE: Gate = Gate::new();
    fn gated(from: &Path, to: &Path) -> io::Result<()> {
        GATE.pass();
        rename_checked(from, to)
    }

    let (t, sources) = three("stop");
    let mut ops = Operations::new(gated, quiet());
    ops.submit(Effect::FileOp { id: 3, request: transfer(TransferKind::Move, sources, t.at("to")) });
    // The first of the three is being moved. Ask for a stop, then let it go.
    GATE.arrived();
    assert!(ops.submit(Effect::StopOp { id: 3 }).is_none(), "a stop is always taken, and has no answer of its own");
    GATE.open();

    let (_, outcome) = finish(&mut ops, 3);
    assert!(outcome.cancelled);
    assert_eq!(outcome.created, vec![t.at("to/a.txt")], "what was under way was finished");
    assert_eq!(t.names("to"), ["a.txt"]);
    assert_eq!(t.names("from"), ["b.txt", "c.txt"], "and nothing after it was begun");
    assert_eq!(ops.running(), 0);
}

#[test]
fn a_stop_for_another_operation_or_a_finished_one_does_nothing() {
    let (t, sources) = three("stop-other");
    let mut ops = Operations::new(rename_checked, quiet());
    // No such operation: taken, and nothing happens.
    assert!(ops.submit(Effect::StopOp { id: 99 }).is_none());
    assert_eq!(ops.poll(), None);

    ops.submit(Effect::FileOp { id: 4, request: transfer(TransferKind::Move, sources, t.at("to")) });
    ops.submit(Effect::StopOp { id: 5 });
    let (_, outcome) = finish(&mut ops, 4);
    assert!(!outcome.cancelled, "a stop meant for operation 5 is not for operation 4");
    assert_eq!(t.names("to"), ["a.txt", "b.txt", "c.txt"]);

    // It has answered. Stopping it now is too late and does no harm.
    assert!(ops.submit(Effect::StopOp { id: 4 }).is_none());
    assert_eq!(ops.wait(Duration::from_millis(50)), None);
}

#[test]
fn a_panic_inside_an_operation_is_its_answer() {
    fn broken(_from: &Path, _to: &Path) -> io::Result<()> {
        panic!("rename fell over")
    }

    let (t, sources) = three("panic");
    let (wakes, wake) = wake_counter();
    let mut ops = Operations::new(broken, wake);
    ops.submit(Effect::FileOp { id: 11, request: transfer(TransferKind::Move, sources.clone(), t.at("to")) });
    let (_, outcome) = finish(&mut ops, 11);
    assert_eq!(outcome.failures, vec![OpError::Panicked { message: "rename fell over".to_string() }]);
    assert_eq!(outcome.failed, 1);
    assert!(outcome.created.is_empty());
    assert_eq!(t.names("from"), ["a.txt", "b.txt", "c.txt"], "nothing was moved");
    assert!(wakes.load(Ordering::SeqCst) >= 1);
    assert_eq!(ops.running(), 0);

    // The backend is not the worse for it: a copy uses no rename and works.
    ops.submit(Effect::FileOp { id: 12, request: transfer(TransferKind::Copy, sources, t.at("to")) });
    let (_, outcome) = finish(&mut ops, 12);
    assert_eq!(outcome.created.len(), 3);
}

#[test]
fn two_operations_each_answer_under_their_own_number() {
    static GATE: Gate = Gate::new();
    fn gated(from: &Path, to: &Path) -> io::Result<()> {
        GATE.pass();
        rename_checked(from, to)
    }

    // The application runs one at a time, but nothing here depends on that.
    let (t, sources) = three("two");
    let u = Tree::new("two-b");
    let other = u.file("from/z.txt", b"z");
    u.dir("to");

    let mut ops = Operations::new(gated, quiet());
    ops.submit(Effect::FileOp { id: 1, request: transfer(TransferKind::Move, sources, t.at("to")) });
    GATE.arrived();
    // The second is a copy, which never comes to the gate, and overtakes.
    ops.submit(Effect::FileOp { id: 2, request: transfer(TransferKind::Copy, vec![other], u.at("to")) });
    assert_eq!(ops.running(), 2);
    let (before, outcome) = finish(&mut ops, 2);
    assert_eq!(outcome.created, vec![u.at("to/z.txt")]);
    assert!(before.iter().all(|e| !matches!(e, Event::OpDone { .. })), "operation 1 is still at the gate: {before:?}");
    assert_eq!(ops.running(), 1);

    GATE.open();
    let (_, outcome) = finish(&mut ops, 1);
    assert_eq!(outcome.created.len(), 3);
    assert_eq!(ops.running(), 0);
}

#[test]
fn dropping_the_backend_stops_what_is_running_and_waits_for_it() {
    static GATE: Gate = Gate::new();
    fn gated(from: &Path, to: &Path) -> io::Result<()> {
        GATE.pass();
        rename_checked(from, to)
    }

    let (t, sources) = three("drop");
    let mut ops = Operations::new(gated, quiet());
    ops.submit(Effect::FileOp { id: 1, request: transfer(TransferKind::Move, sources, t.at("to")) });
    GATE.arrived();

    // Closing the window drops the backend. It asks the operation to stop
    // and waits for it, so the gate is opened from another thread a moment
    // after the drop has begun.
    let opener = thread::spawn(|| {
        thread::sleep(Duration::from_millis(100));
        GATE.open();
    });
    let started = Instant::now();
    drop(ops);
    let took = started.elapsed();
    opener.join().expect("opener");

    assert!(took >= Duration::from_millis(50), "the drop returned before the operation had stopped: {took:?}");
    assert!(took < WAIT, "{took:?}");
    // By the time the drop returned the operation had finished the one move
    // it was in the middle of, and had begun no other.
    assert_eq!(t.names("to"), ["a.txt"]);
    assert_eq!(t.names("from"), ["b.txt", "c.txt"]);
}

#[test]
fn an_operation_that_will_not_stop_is_not_waited_for_for_ever() {
    static GATE: Gate = Gate::new();
    fn gated(from: &Path, to: &Path) -> io::Result<()> {
        GATE.pass();
        rename_checked(from, to)
    }

    let (t, sources) = three("stuck");
    let mut ops = Operations::new(gated, quiet()).with_patience(Duration::from_millis(100));
    ops.submit(Effect::FileOp { id: 1, request: transfer(TransferKind::Move, sources, t.at("to")) });
    GATE.arrived();

    // A drive that has stopped answering: the rename does not return.
    let started = Instant::now();
    drop(ops);
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(100), "{took:?}");
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert_eq!(t.names("from"), ["a.txt", "b.txt", "c.txt"], "nothing has been moved yet");

    // Let the thread go, so the scratch folder can be removed under it.
    GATE.open();
    let deadline = Instant::now() + WAIT;
    while t.names("to").is_empty() {
        assert!(Instant::now() < deadline, "the released operation never finished its move");
        thread::sleep(Duration::from_millis(5));
    }
    // It was told to stop before the gate opened, so it moves the one it had
    // in hand and no more.
    thread::sleep(Duration::from_millis(50));
    assert_eq!(t.names("to"), ["a.txt"]);
}
