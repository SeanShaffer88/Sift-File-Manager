//! Sift's native shell: the engine's data, drawn by a GPU instead of a DOM.
//!
//! Layering, and why it is this order:
//!
//!   profile  — decode the binary the generator wrote. Pure, testable anywhere.
//!   view     — turn a profile into fully formatted rows. Pure, testable anywhere.
//!   selection — multi-select arithmetic. Pure, and where users lose work.
//!   shell    — Win32 verbs (open/reveal/context menu). Blocking, off-thread.
//!   app      — egui-on-wgpu painting. The only part that needs a window.
//!
//! Only `app` and `main` need a GPU. The other three compile and are tested on
//! every platform, which is how this milestone gets verified at all: there is no
//! display in the build sandbox, so the parts that touch one are kept as thin as
//! the job allows and the logic is proven headlessly by CI on Windows.

pub mod app;
pub mod profile;
pub mod selection;
pub mod shell;
pub mod view;

/// The 256 px icon, embedded so the window class has artwork even when the
/// executable is moved away from its assets directory.
pub const ICON_PNG: &[u8] = include_bytes!("../../assets/icon-256.png");

/// Where the generator's fixture lives relative to the crate root.
pub const FIXTURE: &[u8] = include_bytes!("../tests/fixtures/acme.bin");
