// web/msx-wasm/src/handle.rs
// ============================================================================
// NOTICE: Full documentation, design decisions, and fix history for this file
// live in docs/guide/browser.md, section "The wasm crate"
// ============================================================================
//! `MsxScene`: a scene held by JavaScript as an object.
//!
//! The playground functions in `lib.rs` keep one scene in a thread local, which
//! is enough for one page with one preview. A page with several scenes needs
//! each one to carry its own state, so this class owns a `Scene` and every
//! method works on that scene alone.

use msx_ast::Scene;
use wasm_bindgen::prelude::*;
use wasm_bindgen::Clamped;

/// Largest canvas the CPU renderer is asked to draw, in pixels.
const MAX_PIXELS: u64 = 64_000_000;

fn js_err<E: ToString>(e: E) -> JsValue {
    JsValue::from_str(&e.to_string())
}

impl MsxScene {
    /// The scene with its animation resolved at `t` seconds of elapsed time.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn frame_at(&self, t: f64) -> Scene {
        msx_anim::resolve_at_time(&self.scene, t)
    }
}

/// A parsed scene, from `.msx` source, a compiled binary or an SVG document.
#[wasm_bindgen]
pub struct MsxScene {
    scene: Scene,
    warnings: Vec<String>,
}

#[wasm_bindgen]
impl MsxScene {
    /// Parses `.msx` source text.
    #[wasm_bindgen(js_name = fromSource)]
    pub fn from_source(source: &str) -> Result<MsxScene, JsValue> {
        let scene = msx::parse_scene(source).map_err(js_err)?;
        Ok(MsxScene { scene, warnings: Vec::new() })
    }

    /// Decodes a compiled scene, the bytes `msx compile` writes. Records this
    /// reader skipped because it does not know them are in `warnings`.
    #[wasm_bindgen(js_name = fromBinary)]
    pub fn from_binary(bytes: &[u8]) -> Result<MsxScene, JsValue> {
        let (scene, warnings) = msx::decode_reporting(bytes).map_err(js_err)?;
        Ok(MsxScene { scene, warnings })
    }

    /// Imports an SVG document. What the importer could not express is in
    /// `warnings`.
    #[wasm_bindgen(js_name = fromSvg)]
    pub fn from_svg(svg: &str) -> Result<MsxScene, JsValue> {
        let imported = msx_svg_import::import_svg(svg).map_err(js_err)?;
        Ok(MsxScene { scene: imported.scene, warnings: imported.warnings })
    }

    /// Canvas width in pixels.
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 {
        self.scene.canvas.width.round().max(1.0) as u32
    }

    /// Canvas height in pixels.
    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 {
        self.scene.canvas.height.round().max(1.0) as u32
    }

    /// Length of the timeline in seconds, 0 for a still scene.
    #[wasm_bindgen(getter)]
    pub fn duration(&self) -> f64 {
        self.scene.effective_duration()
    }

    /// Whether the scene has at least one keyframe track.
    #[wasm_bindgen(getter)]
    pub fn animated(&self) -> bool {
        !self.scene.animations.is_empty()
    }

    /// `once`, `loop` or `ping_pong`.
    #[wasm_bindgen(getter, js_name = loopMode)]
    pub fn loop_mode(&self) -> String {
        self.scene.loop_mode.to_dixscript_str().to_string()
    }

    /// The `source_ref` of every shader the scene defines, as written. A page
    /// fetches these files and hands them to `MsxGpu.addShader` under the same
    /// names, because a browser has no file system for the renderer to read.
    #[wasm_bindgen(getter)]
    pub fn shaders(&self) -> Vec<String> {
        self.scene
            .defs
            .iter()
            .filter_map(|d| match d {
                msx_ast::Def::Shader(s) => Some(s.source_ref.clone()),
                _ => None,
            })
            .collect()
    }

    /// What the importer reported, empty for a scene that did not come from SVG.
    #[wasm_bindgen(getter)]
    pub fn warnings(&self) -> Vec<String> {
        self.warnings.clone()
    }

    /// The frame at `t` seconds of elapsed time as SVG text. The loop mode of
    /// the scene wraps or reverses `t`. The SVG renderer leaves out signed
    /// distance fields and shader fills, which `rgba` draws.
    pub fn svg(&self, t: f64) -> String {
        msx::render(&msx_anim::resolve_at_time(&self.scene, t))
    }

    /// The frame at `t` seconds as straight alpha RGBA, `width * height * 4`
    /// bytes, from the CPU renderer. Shader fills draw their fallback color.
    pub fn rgba(&self, t: f64) -> Result<Clamped<Vec<u8>>, JsValue> {
        if u64::from(self.width()) * u64::from(self.height()) > MAX_PIXELS {
            return Err(js_err("the canvas is too large to rasterize here"));
        }
        let frame = msx_anim::resolve_at_time(&self.scene, t);
        let pixmap = msx_render_cpu::render_to_pixmap(&frame);
        let mut out = Vec::with_capacity(pixmap.pixels().len() * 4);
        for px in pixmap.pixels() {
            let c = px.demultiply();
            out.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
        }
        Ok(Clamped(out))
    }

    /// The scene as `.msx` source text.
    #[wasm_bindgen(js_name = toSource)]
    pub fn to_source(&self) -> Result<String, JsValue> {
        msx_parser::scene_to_msx(&self.scene).map_err(js_err)
    }

    /// The scene as compressed binary, the bytes `msx compile` writes.
    pub fn compile(&self) -> Result<Vec<u8>, JsValue> {
        msx::compile(&self.scene, true).map_err(js_err)
    }
}
