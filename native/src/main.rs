//! Entry point. Loads a profile (a fixture by default), then opens the window.
//!
//! `--dump` prints the decoded listing and exits, which is what CI runs on
//! Windows: it exercises the whole decode-and-format path without needing a
//! display, so a regression in the reader fails the build rather than showing up
//! as a blank window someone has to notice.

use sift_native::app::SiftApp;
use sift_native::view::Model;
use std::time::{SystemTime, UNIX_EPOCH};

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let profile_arg = args
        .windows(2)
        .find(|w| w[0] == "--profile")
        .map(|w| w[1].clone());

    let bytes = match &profile_arg {
        Some(p) => std::fs::read(p)?,
        None => sift_native::FIXTURE.to_vec(),
    };

    let t0 = std::time::Instant::now();
    let model = Model::build(sift_native::profile::parse(&bytes)?.into(), now_ms());
    let decode_ms = t0.elapsed().as_secs_f64() * 1000.0;

    if args.iter().any(|a| a == "--dump") {
        println!("dir {}", model.profile.dir);
        println!("rows {} (decode {:.2} ms)", model.rows.len(), decode_ms);
        for r in &model.rows {
            let tags: Vec<String> = r.tags.iter().map(|(t, _)| t.clone()).collect();
            println!(
                "{:<10} {:>9}  {:<13} {:<28} {}{}",
                r.kind_text,
                r.size_text,
                r.age_text,
                r.name,
                tags.join(","),
                if r.tint_inherited { "  (inherited colour)" } else { "" },
            );
        }
        return Ok(());
    }

    // The icon is the same artwork the web shell and the installer use. It is
    // embedded in the binary twice on purpose: as an RT_GROUP_ICON so Explorer and
    // the taskbar find it without running the app, and decoded here so the window
    // class and Alt-Tab have it at runtime.
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1180.0, 720.0])
        .with_min_inner_size([720.0, 400.0])
        .with_title("Sift");
    match eframe::icon_data::from_png_bytes(sift_native::ICON_PNG) {
        Ok(icon) => viewport = viewport.with_icon(icon),
        Err(e) => eprintln!("sift: window icon unavailable ({e}); running without one"),
    }

    let options = eframe::NativeOptions { viewport, ..Default::default() };

    eframe::run_native(
        "Sift",
        options,
        Box::new(move |_cc| Ok(Box::new(SiftApp::new(model)))),
    )
    .map_err(|e| format!("window failed: {e}"))?;
    Ok(())
}
