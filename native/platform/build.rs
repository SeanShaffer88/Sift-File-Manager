//! Give this crate's integration tests the manifest a real program has.
//!
//! Windows ships two versions of its common controls library and picks one per
//! program, by the manifest embedded in the executable. The task dialog exists
//! only in the newer one. `sift.exe` and the setup program each embed a manifest
//! that asks for it; a test executable has none, so without this the dialog
//! tests would exercise the fallback and never the thing itself.
//!
//! Only integration tests get it (`rustc-link-arg-tests`). The library is not
//! affected, and neither is anything that depends on it.
//!
//! Like the other build scripts here, this asks what the *target* is at run
//! time rather than using `#[cfg(windows)]`, which would ask about the machine
//! doing the building.

use resgen::{Name, Resource};
use std::env;
use std::fs;
use std::path::PathBuf;

const MANIFEST: &str = "tests/tests.manifest";

fn main() {
    for path in [MANIFEST, "build.rs"] {
        println!("cargo:rerun-if-changed={path}");
    }
    let target = |key: &str| env::var(key).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") != "windows" || target("CARGO_CFG_TARGET_ENV") != "msvc" {
        // Only the MSVC linker takes a .res file as an input.
        return;
    }
    match write_manifest() {
        Ok(path) => println!("cargo:rustc-link-arg-tests={}", path.display()),
        // Not fatal: the dialog test says which kind of dialog it got, and
        // fails if it was not the task dialog.
        Err(e) => println!("cargo:warning=test manifest not embedded: {e}"),
    }
}

fn write_manifest() -> Result<PathBuf, String> {
    let out_dir = PathBuf::from(env::var("OUT_DIR").map_err(|_| "OUT_DIR is not set")?);
    let manifest = fs::read(MANIFEST).map_err(|e| format!("{MANIFEST}: {e}"))?;
    let records = [Resource::new(resgen::RT_MANIFEST, Name::Id(resgen::MANIFEST_ID), &manifest)];
    let path = out_dir.join("tests.res");
    fs::write(&path, resgen::write(&records)).map_err(|e| format!("writing {}: {e}", path.display()))?;
    Ok(path)
}
