//! Sift's core: the whole application, minus anything that touches the world.
//!
//! No file system, no clock, no threads, no window, no third-party code. Input
//! arrives as data, state changes in one place, and what comes out is data again:
//! a list of effects to perform and a description of the frame to draw.
//!
//! ```text
//!   input ──▶ state::App ──▶ effects ──▶ (workers, elsewhere) ──▶ events ─┐
//!               ▲   │                                                     │
//!               │   └──▶ layout::build ──▶ Scene + HitMap ──▶ (a renderer) │
//!               └─────────────────────────────────────────────────────────┘
//! ```
//!
//! | Module      | Owns                                                        |
//! |-------------|-------------------------------------------------------------|
//! | `entry`     | what a directory contains                                   |
//! | `paths`     | bringing a path someone wrote into the form that is kept    |
//! | `meta`      | folder colours and tags laid over a listing                 |
//! | `profile`   | decoding the metadata snapshot the Node engine exports      |
//! | `view`      | rows: formatted once, then only re-ordered                  |
//! | `selection` | multi-select arithmetic                                     |
//! | `ops`       | file operations as data: requests, names, outcomes          |
//! | `dnd`       | a drag in progress, and the drop it would make              |
//! | `command`   | the registry every interaction goes through                 |
//! | `input`     | keys and pointer events, toolkit-free                       |
//! | `textfield` | single-line text editing                                    |
//! | `state`     | the application state and the reducer                       |
//! | `effects`   | carrying out the effects that need only a `Scanner`         |
//! | `driver`    | the loop: input in, effects to backends, events back        |
//! | `layout`    | state → `Scene` + `HitMap`                                  |
//! | `scene`     | the drawing and hit-testing vocabulary                      |
//! | `theme`     | colours                                                     |
//! | `ports`     | the traits and error types at the boundary                  |
//! | `perf`      | frame-time statistics, with a floor on what may be claimed  |
//! | `diag`      | the event log                                               |

#![forbid(unsafe_code)]

pub mod command;
pub mod diag;
pub mod dnd;
pub mod driver;
pub mod effects;
pub mod entry;
pub mod geom;
pub mod input;
pub mod layout;
pub mod meta;
pub mod ops;
pub mod paths;
pub mod perf;
pub mod ports;
pub mod profile;
pub mod scene;
pub mod selection;
pub mod state;
pub mod textfield;
pub mod theme;
pub mod view;
