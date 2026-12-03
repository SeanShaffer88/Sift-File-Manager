//! Sift's entry point: read the command line, then open the window.
//!
//! This file is the only one in the repository that names the window toolkit's
//! application framework, and it is kept to the wiring: build the backends, hand
//! them to the driver, and call the adapter once per frame. Everything a user
//! can see or do is decided in `sift-core`; this file decides nothing.
//!
//! In a release build this is a windowed program, not a console one, so that
//! starting it from Explorer does not open a console window beside it. The cost
//! is that a windowed program has no output streams of its own, which is what
//! `attach_parent_console` is for. Started from the Start menu there is no
//! terminal to attach to either, and then the one failure that matters — the
//! window not opening — is said in a dialog, because nothing printed would be
//! read.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod backends;
mod cli;

use cli::{Args, Invocation};
use sift_core::driver::{Driver, Wake};
use sift_core::meta::Metadata;
use sift_core::state::{Event, Level};
use sift_platform::desktop::{self, Dialog, Dismiss, Icon};
use sift_render_egui::Frontend;
use std::process::ExitCode;
use std::sync::Arc;

/// The 256 px icon, embedded so the window has its artwork wherever the
/// executable is moved to. The same image is in the executable's resources for
/// Explorer and the taskbar; this copy is for the window itself and Alt-Tab.
const ICON_PNG: &[u8] = include_bytes!("../../assets/icon-256.png");

const WINDOW: [f32; 2] = [1180.0, 720.0];
/// Small enough that the narrow layout — no sidebar — can actually be reached,
/// and tall enough for the longest menu to be inside it: a row's menu has
/// eleven entries and is 330 high (the core's test of the menu's place,
/// `it_opens_at_the_pointer_and_is_moved_back_to_stay_inside_the_window`,
/// uses this size and fails when the menu outgrows it).
const MIN_WINDOW: [f32; 2] = [420.0, 340.0];

/// The heading of the dialog shown when the window cannot be opened.
const NO_WINDOW: &str = "Sift could not open its window.";

/// What Sift needs in order to draw, said when it did not get it.
///
/// This is a claim about how the program is built, and it stops being true if
/// the build changes: eframe's `wgpu` feature brings wgpu with its Vulkan and
/// OpenGL back ends on Windows and without its Direct3D 12 one, which a program
/// has to ask for by naming wgpu itself. Sift does not, so there is no Direct3D
/// and none of the software rendering that comes with it.
const NEEDS: &str = "Sift draws its window with Vulkan or OpenGL, and this computer offered it neither. \
That is usual on Windows' basic display driver, in most virtual machines and in some remote sessions. \
Installing the driver from the maker of the graphics card is what normally puts it right.";

/// What the dialog says: the reason as the window toolkit gave it, then what
/// Sift needs.
fn no_window_body(reason: &str) -> String {
    format!("{reason}\n\n{NEEDS}")
}

fn main() -> ExitCode {
    let on_terminal = sift_platform::attach_parent_console();

    let args = match cli::parse(std::env::args_os().skip(1)) {
        Ok(Invocation::Run(args)) => args,
        Ok(Invocation::Help) => {
            println!("{}", cli::USAGE);
            return ExitCode::SUCCESS;
        }
        Ok(Invocation::Version) => {
            println!("sift {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("sift: {message}\n\n{}", cli::USAGE);
            return ExitCode::from(2);
        }
    };

    let fold_case = sift_platform::case_insensitive_paths();
    // A snapshot that cannot be read does not stop the window from opening: the
    // folder is still worth showing, and the reason is put in front of the user.
    // With --dump there is no window to show it in, so there it is an error.
    let (meta, profile_problem) = match &args.profile {
        None => (Metadata::default(), None),
        Some(file) => match cli::load_profile(file, fold_case) {
            Ok(meta) => (meta, None),
            Err(problem) => (Metadata::default(), Some(problem)),
        },
    };

    if args.dump {
        if let Some(problem) = profile_problem {
            eprintln!("sift: {problem}");
            return ExitCode::FAILURE;
        }
        let cfg = cli::config(&args, sift_platform::places(), meta, (WINDOW[0], WINDOW[1]));
        return match cli::dump(cfg, cli::DUMP_TIMEOUT) {
            Ok(text) => {
                print!("{text}");
                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("sift: {message}");
                ExitCode::FAILURE
            }
        };
    }

    match open_window(&args, meta, profile_problem) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let reason = e.to_string();
            eprintln!("sift: the window could not be opened: {reason}");
            // Started from the Start menu, that line went nowhere, and a
            // program that is clicked and then does nothing at all gives no
            // one anything to act on. Say it in a window. From a terminal or a
            // script the line above is the answer, and a dialog would only be
            // something for a script to hang on.
            if !on_terminal && !sift_platform::output_is_connected() {
                let body = no_window_body(&reason);
                let dialog = Dialog {
                    title: "Sift",
                    heading: NO_WINDOW,
                    body: &body,
                    icon: Icon::Error,
                    buttons: &[],
                    dismiss: Dismiss::Close,
                    answer_itself: None,
                };
                // If even this cannot be shown there is nothing left to try.
                let _ = desktop::dialog(&dialog);
            }
            ExitCode::FAILURE
        }
    }
}

/// The window: a driver, the adapter that draws it, and nothing else.
struct Shell {
    driver: Driver,
    front: Frontend,
}

impl eframe::App for Shell {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.front.frame(ctx, &mut self.driver, cli::now_ms());
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.front.clear_color()
    }
}

fn open_window(args: &Args, meta: Metadata, profile_problem: Option<String>) -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(WINDOW)
        .with_min_inner_size(MIN_WINDOW)
        // Files dragged from another program are taken by the window and
        // copied into the folder on screen. The toolkit accepts them unless
        // told otherwise; said here, it does not depend on that staying so.
        .with_drag_and_drop(true)
        .with_title("Sift");
    match eframe::icon_data::from_png_bytes(ICON_PNG) {
        Ok(icon) => viewport = viewport.with_icon(icon),
        Err(e) => eprintln!("sift: window icon unavailable ({e}); running without one"),
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };

    // Looked up before the window exists: it touches the disk.
    let cfg = cli::config(args, sift_platform::places(), meta, (WINDOW[0], WINDOW[1]));
    // The folders the system knows by where they are, which a drag must not
    // move. Asked for here for the same reason.
    let fixed = sift_platform::fixed_folders();

    eframe::run_native(
        "Sift",
        options,
        Box::new(move |cc| {
            Frontend::configure(&cc.egui_ctx);

            // Workers finish on their own threads; this is how they get the
            // window to come and collect the result.
            let ctx = cc.egui_ctx.clone();
            let wake: Wake = Arc::new(move || ctx.request_repaint());
            let mut driver = Driver::new(cfg, backends::all(wake));
            driver.notify(Event::KnownFolders { paths: fixed });

            // What the frames are drawn with, for the diagnostics panel.
            if let Some(state) = &cc.wgpu_render_state {
                let info = state.adapter.get_info();
                driver.notify(Event::Backend { label: format!("{:?} \u{00B7} {}", info.backend, info.name) });
            }
            if let Some(problem) = profile_problem {
                driver.notify(Event::Notice {
                    level: Level::Warn,
                    text: format!("Tags and colours were not loaded: {problem}"),
                });
            }
            Ok(Box::new(Shell { driver, front: Frontend::default() }))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reason_the_window_did_not_open_is_passed_on_whole() {
        let reason = "WGPU error: Failed to create wgpu adapter, no suitable adapter found";
        let body = no_window_body(reason);
        // The toolkit's own words first: they are what someone would search for.
        assert!(body.starts_with(reason), "{body}");
        // Then what Sift needs, in a paragraph of its own.
        assert_eq!(body.split("\n\n").count(), 2, "{body}");
        assert!(body.contains("Vulkan or OpenGL"), "{body}");
        assert!(NO_WINDOW.ends_with('.') && !NO_WINDOW.contains('\n'));
    }
}
