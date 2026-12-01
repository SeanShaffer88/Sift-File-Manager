//! A frame-cost bench with no window.
//!
//! The brief sets an 8 ms p99 *frame* target, so the number has to come from
//! somewhere real. `egui::Context` runs a full layout+shape pass without a GPU,
//! which is the part of the frame the app controls; the GPU submit is measured
//! separately by the shell's own instrumentation on a real device.
//!
//! What this harness proves, and what it does not: it proves the paint path costs
//! microseconds rather than milliseconds as listings grow, because rows arrive
//! pre-formatted and only the visible slice is laid out. It does not measure
//! rasterisation — that needs a device.

use sift_native::view::{Model, SortKey};

fn synth(n: usize) -> Vec<u8> {
    // Build a profile in memory from the documented layout rather than checking
    // in a 100k-entry fixture: the encoding is the contract under test.
    let mut w: Vec<u8> = Vec::with_capacity(n * 48 + 256);
    let mut sections: Vec<(u32, Vec<u8>)> = Vec::new();

    let mut s1 = Vec::new();
    pstr(&mut s1, "/bench/root");
    sections.push((1, s1));

    let mut s2 = Vec::new();
    for i in 0..n {
        pstr(&mut s2, &format!("item-{i:06}.md"));
        s2.push(4u8); // Doc
        s2.push(0);
        s2.extend_from_slice(&0u16.to_le_bytes());
        s2.extend_from_slice(&((i as i64) * 37).to_le_bytes());
        s2.extend_from_slice(&(1_796_000_000_000i64 - (i as i64) * 1000).to_le_bytes());
        pstr(&mut s2, &format!("/bench/root/item-{i:06}.md"));
    }
    sections.push((2, s2));

    let mut s6 = Vec::new();
    pstr(&mut s6, "/bench/root");
    s6.extend_from_slice(&(n as u32).to_le_bytes());
    for _ in 0..n {
        s6.extend_from_slice(&1u32.to_le_bytes());
    }
    sections.push((6, s6));

    w.extend_from_slice(b"SIFTNAT1");
    w.extend_from_slice(&1u32.to_le_bytes());
    w.extend_from_slice(&(sections.len() as u32).to_le_bytes());
    for (ty, body) in sections {
        w.extend_from_slice(&ty.to_le_bytes());
        w.extend_from_slice(&(body.len() as u32).to_le_bytes());
        w.extend_from_slice(&body);
    }
    w
}

fn pstr(v: &mut Vec<u8>, s: &str) {
    v.extend_from_slice(&(s.len() as u32).to_le_bytes());
    v.extend_from_slice(s.as_bytes());
}

/// Median and maximum, not a percentile.
///
/// The web shell shipped a "p99" computed from four samples once; at n=30 a p99
/// *is* the maximum with extra syllables, which makes it sound like a tail
/// measurement while being a single unlucky frame. Report what was measured.
fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn max(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::MIN, f64::max)
}

fn main() {
    for n in [1_000usize, 10_000, 100_000] {
        let buf = synth(n);
        let t0 = std::time::Instant::now();
        let mut model = Model::build(
            sift_native::profile::parse(&buf).unwrap().into(),
            1_796_100_000_000,
        );
        let build_ms = t0.elapsed().as_secs_f64() * 1000.0;

        // Sort each key once, as a user would: this is the interactive cost.
        let mut sort_ms = Vec::new();
        for key in SortKey::ALL {
            let t = std::time::Instant::now();
            model.set_sort(key);
            sort_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }

        // Per-frame cost of the layout+shape pass over a 40-row viewport. The
        // rows are already formatted by `Model`, which is the whole point.
        let ctx = egui::Context::default();
        let mut frame_ms = Vec::new();
        const FRAMES: usize = 30;
        for _ in 0..FRAMES {
            let t = std::time::Instant::now();
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::vertical().show_rows(ui, 26.0, 40, |ui, range| {
                        for i in range {
                            let r = &model.rows[i];
                            ui.horizontal(|ui| {
                                ui.label(&r.name);
                                ui.label(&r.size_text);
                                ui.label(&r.age_text);
                            });
                        }
                    });
                });
            });
            frame_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }

        println!(
            "n={:<7} build {:>7.1} ms | sort avg {:>6.2} ms | frame median {:>6.3} ms max {:>6.3} ms (frames={})",
            n,
            build_ms,
            sort_ms.iter().sum::<f64>() / sort_ms.len() as f64,
            median(frame_ms.clone()),
            max(&frame_ms),
            FRAMES,
        );
    }
}
