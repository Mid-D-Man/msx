// render/msx-render-gpu/tests/golden.rs
// ============================================================================
// NOTICE: Full documentation for this file lives in
// docs/guide/rendering-backends.md, section "Golden images"
// ============================================================================
//! The GPU renderer against the CPU golden images. Each frozen source in
//! `tests/golden/source` is drawn on the GPU and compared with the PNG the CPU
//! renderer made of it. A shader scene is skipped, since the CPU draws its
//! fallback color. The device lab makes the same comparison on a phone.

use std::fs;
use std::path::PathBuf;

use msx_ast::Def;
use msx_render_core::RenderTarget;
use msx_render_gpu::GpuRenderer;

/// Mean level difference per channel past which a picture counts as wrong.
const MEAN: f64 = 3.0;

fn golden() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden")
}

#[test]
fn gpu_renders_stay_close_to_the_cpu_golden_images() {
    let Ok(renderer) = GpuRenderer::new() else {
        eprintln!("skipping: no GPU adapter available in this environment");
        return;
    };
    let source_dir = golden().join("source");
    let mut files: Vec<PathBuf> = fs::read_dir(&source_dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "msx"))
        .collect();
    files.sort();
    assert!(files.len() >= 40);

    let mut failures = Vec::new();
    let mut checked = 0;
    for path in files {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let scene = msx_parser::parse_scene(&fs::read_to_string(&path).unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
        if scene.defs.iter().any(|d| matches!(d, Def::Shader(_))) {
            continue;
        }
        let want = image::load_from_memory(&fs::read(golden().join("png").join(format!("{name}.png"))).unwrap()).unwrap().to_rgba8();
        let mut target = RenderTarget::new(want.width(), want.height());
        renderer.render_with_shader_dir(&scene, &mut target, &source_dir, 0.0);

        let mut sum = 0u64;
        for y in 0..want.height() {
            for x in 0..want.width() {
                let (g, w) = (target.get_pixel(x, y), want.get_pixel(x, y).0);
                if g[3] == 0 && w[3] == 0 {
                    continue;
                }
                sum += g.iter().zip(w).map(|(a, b)| u64::from(a.abs_diff(b))).sum::<u64>();
            }
        }
        let mean = sum as f64 / f64::from(want.width() * want.height() * 4);
        eprintln!("{name}: mean {mean:.2}");
        checked += 1;
        if mean > MEAN {
            failures.push(format!("{name}: mean {mean:.2}"));
        }
    }
    assert!(checked >= 30, "only {checked} scenes were compared");
    assert!(failures.is_empty(), "GPU pictures far from the CPU golden images (limit {MEAN}):\n{}", failures.join("\n"));
}
