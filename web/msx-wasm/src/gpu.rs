// web/msx-wasm/src/gpu.rs
// ============================================================================
// NOTICE: Full documentation, design decisions, and fix history for this file
// live in docs/guide/browser.md, section "WebGPU"
// ============================================================================
//! `MsxGpu`: a scene drawn by the GPU renderer into a canvas through WebGPU.
//!
//! The renderer draws into an `Rgba8Unorm` texture of its own. This class owns
//! the canvas surface, configured with the same format, and copies each frame
//! across, so nothing is read back to the CPU, which a browser cannot wait for.
//! Only a browser build has it.

use std::path::Path;

use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

use crate::handle::MsxScene;

fn js_err<E: ToString>(e: E) -> JsValue {
    JsValue::from_str(&e.to_string())
}

/// A canvas bound to the GPU renderer.
#[wasm_bindgen]
pub struct MsxGpu {
    renderer: msx_render_gpu::GpuRenderer,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    canvas: HtmlCanvasElement,
}

#[wasm_bindgen]
impl MsxGpu {
    /// Binds `canvas`, which must not have another context. Fails with a
    /// message when the browser has no WebGPU, no adapter, or a canvas that
    /// cannot take `rgba8unorm`, so the caller can fall back to the CPU.
    pub async fn create(canvas: HtmlCanvasElement) -> Result<MsxGpu, JsValue> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::BROWSER_WEBGPU,
            flags: Default::default(),
            memory_budget_thresholds: Default::default(),
            backend_options: Default::default(),
        });
        let surface = instance.create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone())).map_err(js_err)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, force_fallback_adapter: false, compatible_surface: Some(&surface) })
            .await
            .map_err(|e| js_err(format!("no WebGPU adapter: {e}")))?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("msx-web device"),
                required_features: wgpu::Features::empty(),
                required_limits: adapter.limits(),
                memory_hints: wgpu::MemoryHints::default(),
                trace: wgpu::Trace::Off,
            })
            .await
            .map_err(|e| js_err(format!("no WebGPU device: {e}")))?;

        let caps = surface.get_capabilities(&adapter);
        if !caps.formats.contains(&wgpu::TextureFormat::Rgba8Unorm) {
            return Err(js_err("the canvas does not offer rgba8unorm"));
        }
        let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) { wgpu::CompositeAlphaMode::PreMultiplied } else { caps.alpha_modes.first().copied().unwrap_or(wgpu::CompositeAlphaMode::Auto) };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_DST,
            format: wgpu::TextureFormat::Rgba8Unorm,
            width: canvas.width().max(1),
            height: canvas.height().max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: Vec::new(),
        };
        surface.configure(&device, &config);
        Ok(MsxGpu { renderer: msx_render_gpu::GpuRenderer::from_device(device, queue), surface, config, canvas })
    }

    /// Gives the renderer the WGSL of a shader under the `source_ref` the scene
    /// uses for it (see `MsxScene.shaders`). A shader fill whose source was
    /// never added paints its fallback color.
    #[wasm_bindgen(js_name = addShader)]
    pub fn add_shader(&self, path: &str, wgsl: &str) {
        msx_render_gpu::register_shader_source(path, wgsl);
    }

    /// Whether the edges of shapes and text are antialiased, which is the
    /// default.
    #[wasm_bindgen(getter)]
    pub fn antialias(&self) -> bool {
        self.renderer.antialiasing()
    }

    #[wasm_bindgen(setter)]
    pub fn set_antialias(&mut self, on: bool) {
        self.renderer.set_antialiasing(on);
    }

    /// Draws the frame at `t` seconds of elapsed time, and resizes the canvas
    /// to the scene when they differ.
    pub fn draw(&mut self, scene: &MsxScene, t: f64) -> Result<(), JsValue> {
        let frame = self.renderer.render_to_frame(&scene.frame_at(t), Path::new(""), t as f32);
        let (width, height) = (frame.width(), frame.height());
        if self.config.width != width || self.config.height != height {
            self.config.width = width;
            self.config.height = height;
            self.canvas.set_width(width);
            self.canvas.set_height(height);
            self.surface.configure(self.renderer.device(), &self.config);
        }
        let output = self.surface.get_current_texture().map_err(js_err)?;
        let mut encoder = self.renderer.device().create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("msx-web present") });
        encoder.copy_texture_to_texture(frame.texture().as_image_copy(), output.texture.as_image_copy(), wgpu::Extent3d { width, height, depth_or_array_layers: 1 });
        self.renderer.queue().submit(std::iter::once(encoder.finish()));
        output.present();
        Ok(())
    }
}
