//! Embed the icon, manifest and version info into `sift.exe`.
//!
//! Why there is no resource crate here: the job is "generate one `.res` file and
//! point the linker at it". The format is short, and the two usual options both cost
//! more than they save — `rc.exe` is a Windows SDK tool that cannot run on the Linux
//! job, and a crate wrapping it is a dependency in the build graph for a job that is
//! covered by `cargo test` in `resgen`.
//!
//! A build script cannot import the library of the package it builds, which is why
//! the writer is a workspace crate (`resgen`) rather than a module here: as a
//! build-dependency it is the same code the tests run.
//!
//! Failure policy: a missing toolchain is a warning, so `cargo build` still works on a
//! machine without MSVC. A malformed resource is also a warning here and an error in
//! CI, where `check-pe-resources.ps1` reads the finished executable and fails the job.
//! Shipping a binary with no icon is the bug this exists to prevent, and the only way
//! to be sure is to inspect the output rather than trust the step.
//!
//! What breaks if this is skipped, both visible immediately: `sift.exe` shows the
//! generic application icon everywhere, and Windows treats the window as DPI-unaware
//! so it bitmap-stretches on a scaled display.

// Deliberately no top-level imports: everything below is used only on Windows, and a
// `use` that is dead on the Linux job is a clippy error there (`-D warnings`). Keeping
// them inside the `#[cfg(windows)]` function is what makes one file serve both jobs.

fn main() {
    for f in [
        "res/sift.exe.manifest",
        "../assets/sift.ico",
        "../native/resgen/src/lib.rs",
        "../native/resgen/src/version.rs",
        "../native/resgen/src/ico.rs",
    ] {
        println!("cargo:rerun-if-changed={f}");
    }
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(windows)]
    if let Err(e) = embed() {
        println!("cargo:warning=resources not embedded: {e}");
    }
    #[cfg(not(windows))]
    {
        // Nothing to write into an ELF binary; the Linux job is here for the logic.
        println!("cargo:warning=not a Windows target: no icon, manifest or version embedded");
    }
}

#[cfg(windows)]
fn embed() -> Result<(), String> {
    use std::env;
    use std::fs;
    use std::path::PathBuf;

    use resgen::{Name, Resource, VersionInfo};

    let out_dir = PathBuf::from(env::var("OUT_DIR").map_err(|_| "OUT_DIR is not set")?);

    // ---- inputs -----------------------------------------------------------
    let ico = fs::read("../assets/sift.ico").map_err(|e| format!("assets/sift.ico: {e}"))?;
    let images = resgen::ico::parse(&ico).map_err(|e| format!("assets/sift.ico: {e}"))?;
    let manifest =
        fs::read("res/sift.exe.manifest").map_err(|e| format!("res/sift.exe.manifest: {e}"))?;

    // ---- records ----------------------------------------------------------
    // Each image becomes an RT_ICON with ids from 1, and the group lists the same ids
    // in the same order. A group that names an id with no image shows a blank icon,
    // so the two are built from one loop rather than two parallel lists.
    let mut group_entries = Vec::with_capacity(images.len());
    let mut records = Vec::with_capacity(images.len() + 3);
    for (i, image) in images.iter().enumerate() {
        let id = u16::try_from(i + 1).map_err(|_| "more than 65535 icon images")?;
        group_entries.push((
            id,
            image.width,
            image.height,
            image.data.len(),
            1,
            image.bits,
        ));
        records.push(Resource::new(resgen::RT_ICON, Name::Id(id), image.data));
    }

    let group = resgen::group_icon(&group_entries);
    records.push(Resource::new(
        resgen::RT_GROUP_ICON,
        Name::Id(resgen::MAIN_ICON_GROUP_ID),
        &group,
    ));
    records.push(Resource::new(
        resgen::RT_MANIFEST,
        Name::Id(resgen::MANIFEST_ID),
        &manifest,
    ));

    let version = resgen::version_info(&VersionInfo {
        file_description: "Sift",
        product_name: "Sift File Manager",
        company: "Sift",
        copyright: "Copyright (C) 2026 Sift",
        file_version: version_tuple(),
        product_version: version_tuple(),
        original_filename: "sift.exe",
        internal_name: "sift",
    });
    records.push(Resource::new(
        resgen::RT_VERSION,
        Name::Id(resgen::VERSION_ID),
        &version,
    ));

    // ---- output -----------------------------------------------------------
    let path = out_dir.join("sift.res");
    fs::write(&path, resgen::write(&records))
        .map_err(|e| format!("writing {}: {e}", path.display()))?;

    // Passed straight to link.exe on the MSVC target. The .res already carries
    // RT_MANIFEST, so /MANIFEST:EMBED must not also be set: the two would compete for
    // the same resource id and the link fails on a duplicate.
    println!("cargo:rustc-link-arg={}", path.display());
    Ok(())
}

/// Version numbers from `CARGO_PKG_VERSION`, which is `0.1.0`.
///
/// A pre-release suffix is dropped: the numeric fields have no room for it, and the
/// text fields carry it instead.
#[cfg(windows)]
fn version_tuple() -> (u16, u16, u16, u16) {
    let raw = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let mut parts = raw.split('.').map(|p| {
        p.split('-')
            .next()
            .and_then(|n| n.parse::<u16>().ok())
            .unwrap_or(0)
    });
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        0,
    )
}
