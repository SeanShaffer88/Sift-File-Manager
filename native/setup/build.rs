//! Put the files to install inside the setup program, and give it its icon,
//! manifest and version.
//!
//! **The files.** `SIFT_SETUP_PAYLOAD` names a folder holding what to install:
//! `sift.exe`, and the licence files if they are there. Each is embedded with
//! `include_bytes!`, so the finished program needs nothing beside it. The names
//! are checked against the list in `sift-install` — the same list the program
//! itself enforces — and anything else in the folder stops the build: a stray
//! file there is a mistake in whatever assembled it, and a setup program is the
//! wrong place to find that out later.
//!
//! Without the variable the program is built carrying nothing. That is what
//! `cargo test` and `cargo clippy` build, and what a plain `cargo build`
//! produces; such a copy says so when asked to install, and can still remove.
//! CI does not rely on the variable having been set: it installs with the
//! result and compares what arrives with what was meant to be carried.
//!
//! **The version.** The workspace's, unless `SIFT_SETUP_VERSION` says otherwise.
//!
//! **Where libraries are looked for.** The program is linked so that the
//! libraries it names are loaded from the Windows system folder only
//! (`/DEPENDENTLOADFLAG:0x800`). A setup program is run from the downloads
//! folder, and by default Windows would look there first.
//!
//! Like the other build scripts here, this asks what the *target* is at run
//! time: `#[cfg(windows)]` would ask about the machine doing the building.

use resgen::VersionInfo;
use sift_install::payload::{CARRIED, PROGRAM};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

const MANIFEST: &str = "res/sift-setup.exe.manifest";
const ICON: &str = "../../assets/sift.ico";
const PAYLOAD_VAR: &str = "SIFT_SETUP_PAYLOAD";
const VERSION_VAR: &str = "SIFT_SETUP_VERSION";

fn main() {
    for path in [MANIFEST, ICON, "build.rs"] {
        println!("cargo:rerun-if-changed={path}");
    }
    for var in [PAYLOAD_VAR, VERSION_VAR] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("cargo sets OUT_DIR for a build script"));

    // A wrong version or a wrong payload stops the build. Neither has a
    // sensible fallback: the alternative is a setup program that installs
    // something other than what it says.
    let version = version();
    println!("cargo:rustc-env={VERSION_VAR}={version}");

    let folder = env::var_os(PAYLOAD_VAR).filter(|v| !v.is_empty()).map(PathBuf::from);
    let source = match payload_source(folder.as_deref()) {
        Ok(source) => source,
        Err(problem) => panic!("{PAYLOAD_VAR}: {problem}"),
    };
    let path = out_dir.join("payload.rs");
    fs::write(&path, source).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if msvc {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
    // As for sift.exe: a resource that cannot be built is a warning, so the
    // program still builds, and CI reads the finished file to see they are there.
    match write_resources(&out_dir, &version) {
        Ok(path) if msvc => println!("cargo:rustc-link-arg-bins={}", path.display()),
        Ok(path) => println!(
            "cargo:warning=resources written to {} but not linked: only the MSVC linker takes a .res file directly",
            path.display()
        ),
        Err(e) => println!("cargo:warning=resources not embedded: {e}"),
    }
}

/// The version this setup program installs and reports: three numbers.
fn version() -> String {
    let given = env::var(VERSION_VAR).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let version = given.unwrap_or_else(|| env::var("CARGO_PKG_VERSION").unwrap_or_default());
    let numbers: Vec<&str> = version.split('.').collect();
    let well_formed =
        numbers.len() == 3 && numbers.iter().all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    assert!(well_formed, "{VERSION_VAR}: {version:?} is not a version of the form 1.2.3");
    version
}

/// The Rust source of the list of carried files.
fn payload_source(folder: Option<&Path>) -> Result<String, String> {
    let mut source = String::from(
        "// Written by build.rs: the files this setup program carries.\n\
         pub const PAYLOAD: &[(&str, &[u8])] = &[\n",
    );
    if let Some(folder) = folder {
        let mut found = Vec::new();
        for entry in fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))? {
            let entry = entry.map_err(|e| format!("{}: {e}", folder.display()))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !CARRIED.contains(&name.as_str()) {
                return Err(format!(
                    "{} is in {}, and is not a file Sift's setup installs ({})",
                    name,
                    folder.display(),
                    CARRIED.join(", ")
                ));
            }
            found.push(name);
        }
        if !found.iter().any(|name| name == PROGRAM) {
            return Err(format!("there is no {PROGRAM} in {}", folder.display()));
        }
        // In the order they are installed, whatever order the folder lists them in.
        for name in CARRIED.iter().filter(|name| found.iter().any(|f| f == *name)) {
            let path = std::path::absolute(folder.join(name)).map_err(|e| format!("{name}: {e}"))?;
            let meta = fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if !meta.is_file() || meta.len() == 0 {
                return Err(format!("{} is empty, or is not a file", path.display()));
            }
            let text = path.to_str().ok_or_else(|| format!("{} is not a path that can be written in source", path.display()))?;
            println!("cargo:rerun-if-changed={text}");
            // Writing to a String cannot fail.
            let _ = writeln!(source, "    ({name:?}, include_bytes!({text:?}) as &[u8]),");
        }
    }
    source.push_str("];\n");
    Ok(source)
}

/// Build `OUT_DIR/sift-setup.res` and return where it is.
fn write_resources(out_dir: &Path, version: &str) -> Result<PathBuf, String> {
    let ico = fs::read(ICON).map_err(|e| format!("{ICON}: {e}"))?;
    let manifest = fs::read(MANIFEST).map_err(|e| format!("{MANIFEST}: {e}"))?;
    let mut parts = version.split('.').map(|part| part.parse::<u16>().unwrap_or(0));
    let numbers = (parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0), 0);
    let info = VersionInfo {
        file_description: "Sift Setup",
        product_name: "Sift File Manager",
        company: "Sean Shaffer",
        copyright: "Copyright (C) 2026 Sean Shaffer",
        file_version: numbers,
        product_version: numbers,
        original_filename: "Sift-Setup.exe",
        internal_name: "sift-setup",
    };
    let image = resgen::executable(&ico, &manifest, &info).map_err(|e| format!("{ICON}: {e}"))?;
    let path = out_dir.join("sift-setup.res");
    fs::write(&path, image).map_err(|e| format!("writing {}: {e}", path.display()))?;
    Ok(path)
}
