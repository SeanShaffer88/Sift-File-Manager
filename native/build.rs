//! Embed the icon, manifest and version info into `sift.exe`.
//!
//! Why there is no resource crate here: the job is "generate one `.res` file and
//! point the linker at it". The format is short, and the two usual options both cost
//! more than they save — `rc.exe` is a Windows SDK tool that cannot run on the Linux
//! job, and a crate wrapping it is a dependency in the build graph for a job that is
//! covered by `cargo test` in `resgen`.
//!
//! A build script cannot import the library of the package it builds, which is why
//! the writer is a crate of its own (`nodeps/resgen`) rather than a module here: as a
//! build-dependency it is the same code the tests run.
//!
//! Everything below is compiled on every machine, whatever is being built. A build
//! script runs on the machine doing the building, so `#[cfg(windows)]` here would ask
//! about the wrong computer — and would leave the resource code uncompiled, and so
//! unchecked, everywhere except on Windows. The question that matters is what the
//! *target* is, and cargo answers that at run time.
//!
//! Failure policy: a resource that cannot be built is a warning, so `cargo build`
//! still produces a program. CI does not rely on that warning being noticed:
//! `check-pe-resources.ps1` reads the finished executable and fails the job if the
//! icon or the manifest is not in it.
//!
//! What breaks if this is skipped, both visible immediately: `sift.exe` shows the
//! generic application icon everywhere, and Windows treats the window as DPI-unaware
//! so it bitmap-stretches on a scaled display.

use resgen::VersionInfo;
use std::env;
use std::fs;
use std::path::PathBuf;

const MANIFEST: &str = "res/sift.exe.manifest";
const ICON: &str = "../assets/sift.ico";

fn main() {
    // resgen itself is a build-dependency: cargo rebuilds and reruns this script
    // when it changes, so only the data files need listing.
    for path in [MANIFEST, ICON, "build.rs"] {
        println!("cargo:rerun-if-changed={path}");
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        // Nothing to put in a program that is not a Windows executable.
        return;
    }
    match write_resources() {
        Ok(path) => {
            if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
                // link.exe takes a .res file as an input like any object file.
                // The .res already carries RT_MANIFEST, so /MANIFEST:EMBED must
                // not also be set: the two would compete for the same resource id
                // and the link fails on a duplicate.
                println!("cargo:rustc-link-arg={}", path.display());
            } else {
                println!(
                    "cargo:warning=resources written to {} but not linked: only the MSVC linker takes a .res file directly",
                    path.display()
                );
            }
        }
        Err(e) => println!("cargo:warning=resources not embedded: {e}"),
    }
}

/// Build `OUT_DIR/sift.res` and return where it is.
fn write_resources() -> Result<PathBuf, String> {
    let out_dir = PathBuf::from(env::var("OUT_DIR").map_err(|_| "OUT_DIR is not set")?);

    // ---- inputs -----------------------------------------------------------
    let ico = fs::read(ICON).map_err(|e| format!("{ICON}: {e}"))?;
    let manifest = fs::read(MANIFEST).map_err(|e| format!("{MANIFEST}: {e}"))?;

    // ---- records ----------------------------------------------------------
    // The icon's images, the group that names them, the manifest and the
    // version block, in the one arrangement the setup program is built from too.
    let numbers = version_tuple(&env::var("CARGO_PKG_VERSION").unwrap_or_default());
    let version = VersionInfo {
        file_description: "Sift",
        product_name: "Sift File Manager",
        company: "Sean Shaffer",
        copyright: "Copyright (C) 2026 Sean Shaffer",
        file_version: numbers,
        product_version: numbers,
        original_filename: "sift.exe",
        internal_name: "sift",
    };
    let image = resgen::executable(&ico, &manifest, &version).map_err(|e| format!("{ICON}: {e}"))?;

    // ---- output -----------------------------------------------------------
    let path = out_dir.join("sift.res");
    fs::write(&path, image).map_err(|e| format!("writing {}: {e}", path.display()))?;
    Ok(path)
}

/// The numeric version fields, from the package version.
///
/// A pre-release suffix is dropped: the numeric fields have no room for it, and the
/// text fields carry it instead. Anything that is not a number counts as zero.
fn version_tuple(raw: &str) -> (u16, u16, u16, u16) {
    let mut parts = raw.split('.').map(|p| p.split('-').next().and_then(|n| n.parse::<u16>().ok()).unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0), 0)
}
