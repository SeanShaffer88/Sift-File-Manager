//! Embed the Windows resources: an RT_GROUP_ICON and the application manifest.
//!
//! Two things break if this is skipped, and both are visible immediately:
//! `sift.exe` shows the generic application icon everywhere, and Windows treats
//! the window as DPI-unaware so it bitmap-stretches it on a scaled display.
//!
//! Guarded by `cfg(windows)` so the crate still builds on the Linux CI job, where
//! there is no rc.exe. `embed-resource` does the heavy lifting; this only decides
//! when it should run.

fn main() {
    println!("cargo:rerun-if-changed=res/sift.rc");
    println!("cargo:rerun-if-changed=res/sift.exe.manifest");
    println!("cargo:rerun-if-changed=res/icon.ico");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("res/icon.ico");
        res.set_manifest_file("res/sift.exe.manifest");
        // The .rc file is the alternative path; embed-resource can do either, and
        // the manifest above needs to be *the* manifest, so it is set explicitly
        // rather than compiled from the .rc that also names one.
        if let Err(e) = res.compile() {
            // A resource failure must not silently ship a generic icon, but it also
            // must not stop a developer building the app itself.
            println!("cargo:warning=resource compile failed: {e}");
        }
        let _ = std::path::Path::new("res/sift.rc");
    }
}
