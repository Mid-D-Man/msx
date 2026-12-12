// render/msx-render-cpu/tests/golden.rs
// ============================================================================
// NOTICE: Full documentation for this file lives in
// docs/guide/rendering-backends.md, section "Golden images"
// ============================================================================
//! CPU golden images. Each frozen source in `tests/golden/source` renders to
//! the PNG of the same name in `tests/golden/png`. `MSX_BLESS=1` rewrites
//! them after a deliberate rendering change.

use std::fs;
use std::path::{Path, PathBuf};

/// A pixel counts as changed when a channel moves by more than this.
const LEVELS: u8 = 3;
/// Changed pixels allowed in one image, as a share of its pixels.
const SHARE: f64 = 0.001;

fn golden() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden")
}

fn sources(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)
        .expect("tests/golden/source")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "msx"))
        .collect();
    out.sort();
    out
}

fn straight_rgba(pixmap: &tiny_skia::Pixmap) -> Vec<u8> {
    pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}

#[test]
fn cpu_renders_match_the_golden_images() {
    let bless = std::env::var_os("MSX_BLESS").is_some();
    let source_dir = golden().join("source");
    let png_dir = golden().join("png");
    let files = sources(&source_dir);
    assert!(files.len() >= 40, "found only {} golden sources", files.len());

    let mut failures = Vec::new();
    for path in files {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let text = fs::read_to_string(&path).unwrap();
        let scene = msx_parser::parse_scene(&text).unwrap_or_else(|e| panic!("{name}: parse failed: {e}"));
        let pixmap = msx_render_cpu::render_to_pixmap_with_base_dir(&scene, &source_dir);
        let png_path = png_dir.join(format!("{name}.png"));
        if bless {
            fs::create_dir_all(&png_dir).unwrap();
            fs::write(&png_path, pixmap.encode_png().unwrap()).unwrap();
            continue;
        }

        let bytes = fs::read(&png_path).unwrap_or_else(|e| panic!("{}: {e}", png_path.display()));
        let want = image::load_from_memory(&bytes).unwrap_or_else(|e| panic!("{name}: {e}")).to_rgba8();
        if (want.width(), want.height()) != (pixmap.width(), pixmap.height()) {
            failures.push(format!("{name}: size {}x{}, golden {}x{}", pixmap.width(), pixmap.height(), want.width(), want.height()));
            continue;
        }
        let got = straight_rgba(&pixmap);
        let mut changed = 0usize;
        let mut worst = 0u8;
        for (a, b) in got.chunks(4).zip(want.as_raw().chunks(4)) {
            let d = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
            worst = worst.max(d);
            if d > LEVELS {
                changed += 1;
            }
        }
        let pixels = (pixmap.width() * pixmap.height()) as f64;
        if changed as f64 > pixels * SHARE {
            failures.push(format!("{name}: {changed} pixels changed, worst by {worst} levels"));
        }
    }
    assert!(
        failures.is_empty(),
        "CPU renders differ from tests/golden/png. If the change is meant, rerun with MSX_BLESS=1.\n{}",
        failures.join("\n")
    );
}
