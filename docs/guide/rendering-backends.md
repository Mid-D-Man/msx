# Rendering backends

MSX has three renderers. They share the scene model, so one file can go to any of them, but they do not draw every feature. This page lists what each one does today.

| Renderer | Crate | Output | Needs |
|---|---|---|---|
| SVG | `msx-render-svg` | SVG text | nothing |
| CPU | `msx-render-cpu` | PNG, animated GIF | nothing |
| GPU | `msx-render-gpu` | PNG, animated GIF | the `gpu` Cargo feature and a GPU adapter, which can be a software one |

The CPU renderer rasterizes with `tiny-skia`, and evaluates signed distance fields and splats per pixel. The GPU renderer tessellates shapes with `lyon` and draws through `wgpu`.

## Support matrix

| Feature | SVG | CPU | GPU |
|---|---|---|---|
| Rect, circle, ellipse, line, polyline, polygon, path | yes | yes | yes |
| Text | yes | yes, Noto Sans only | yes, Noto Sans only |
| Image | yes | yes | yes |
| Group, use | yes | yes | yes, but a `use` of an `sdf` node, splat or image draws nothing |
| Group style reaching its children | yes | no | no |
| Linear and radial gradients | interpolated | interpolated | interpolated |
| Conic gradient | not drawn | yes | yes |
| Shader fills | `fallback_color` | `fallback_color` | runs the WGSL |
| Signed distance fields | omitted | yes | yes |
| Gaussian splats | approximated | yes | yes |
| Layer opacity and blend modes | yes, see below | yes | yes |
| Layer effects | all eight | all eight | `blur`, `blur_xy`, `color_matrix` and `graph` |
| Layer `clip` | not enforced | not documented | not documented |
| Layer `clip_path` | `clipPath` element | antialiased mask | mask texture, hard edges |
| Layer `mask` | `mask` element | buffer scaled by luminance or alpha | texture multiplied by luminance or alpha |
| Viewbox | yes | no | no |
| Keyframe animation | static frames | GIF | GIF |

Where a gradient is not interpolated, the paint is the average of its stops. That applies to gradient fills of `sdf` nodes and splats on the CPU and GPU renderers.

## Notes on each renderer

### SVG

- Every style key is written into the output, which makes SVG the reference for what a style means.
- Layers become groups with `mix-blend-mode` and a generated filter chain for effects. The blend modes `subtract` and `divide` have no CSS counterpart and are written as `normal`.
- An `sdf` element is replaced by a comment. Splats become a three stop radial gradient that reaches out to 2.4 sigma.
- A conic gradient has no SVG form. A comment is written and the fill is not drawn.

### CPU

- The rasterizer applies stroke width, dashes, caps, joins, the miter limit, the fill rule, `fill_opacity` and `stroke_opacity`.
- Compositing for layers uses the shared blend functions in `msx-render-core`, which cover all twelve modes.
- Text is drawn as glyph outlines from embedded Noto Sans faces, through the same path pipeline as other shapes. `font_family` is ignored and there is no OpenType shaping beyond pair kerning. See [Text](text.md).
- Linear and radial gradients are `tiny-skia` shaders mapped through the bounding box. Conic gradients have no `tiny-skia` shader, so the renderer rasterizes the shape coverage and colors each covered pixel itself.

### GPU

- Elements draw in document order. Neighboring elements of one kind (vector shape, shader fill, `sdf` node, splat, image) share one draw, and a new draw starts when the kind changes.
- Shapes, text and gradients share one vertex batch. A gradient is evaluated per fragment from its bounding box, so it interpolates on fills and strokes, and a gradient holds at most 32 stops. A longer list is resampled to 32 evenly spaced stops, which softens any hard stop past that limit.
- Text is drawn from the same embedded Noto Sans outlines as on the CPU renderer. Shape and text edges are not antialiased.
- A shader fill runs for real on shapes, SDF nodes, splats and shapes inside layers. Shader strokes fall back to the flat color, and a shape's `opacity` is not multiplied into the shader output.
- When the shader file cannot be read, the GPU renderer paints `fallback_color` and prints a line on the standard error stream.
- Layers composite in an isolated buffer with all twelve blend modes, and `blur`, `blur_xy`, `color_matrix` and `graph` are the effects implemented. The shadows and the glows are skipped.
- A caller that cannot block, which means a browser, uses `GpuRenderer::new_async` or `GpuRenderer::from_device` to build the renderer, and `render_to_frame` to draw into a texture that stays on the GPU. `render_with_shader_dir` is `render_to_frame` followed by a read back. `register_shader_source` hands the renderer the WGSL of a shader by path, and it is consulted before the file system, because a browser has no files. See [Browser package](browser.md#webgpu).
- A machine with no adapter gets a clear error from the CLI and not a crash.

### The GPU filter graph

A `graph` effect runs as passes of one fragment shader, `filter_graph.wgsl`, over textures the size of the layer. The shader reads every pixel with `textureLoad`, so no sampler filters anything, and one entry point switches on the operation. Intermediate results are `Rgba16Float` textures, and the last pass writes the 8 bit texture that the layer compositor reads.

The order of the nodes, the color space of each node, the regions, and what a node does with its inputs follow `msx-render-cpu`:

- A node with `linear = true` converts what it reads to linear light and the result goes back to sRGB after the last node. A node tracks the space of its result, so a flood is in sRGB, and an offset, a tile and a displacement keep the space of their source.
- A node with a region cuts its result to the region in its last pass. A node with a region that does no pass of its own gets one extra copy for the cut.
- `blur` runs one pass per axis with a Gaussian kernel read in the shader. The radius is capped at 128 pixels, which covers a deviation up to 42, and a larger deviation uses the truncated kernel. The CPU renderer approximates the same blur with box passes, so the two differ by a few levels at an edge.
- `morphology` runs the x pass and then the y pass over the region, with the window of the CPU renderer: `2 * ceil(r)` cells that lean one pixel back, cut at the edge of the region.
- `blend` uses the blend functions of the layer compositor, copied into the shader.
- `merge` paints its inputs over an empty picture one pass at a time.
- `convolve_matrix` and `component_transfer` read their kernel and tables from a storage buffer.
- `displacement_map` rounds half away from zero, as Rust does, because WGSL `round` goes to even.

- `turbulence` builds the lattice of the reference code on the CPU, from the seed, and gives the shader the selector, the gradients and the stitch values of each octave in the storage buffer. The shader sums the octaves per pixel. The cell is read as 4096 plus the floor and the offset as what is left, so the 4096 does not cost the offset any bits in `f32`. The stitch values go through `i32`, so a stitched noise with more than about 18 octaves can differ from the CPU renderer.
- `lighting` reads the alpha of its input as a height map. The Sobel normals use the edge kernels of the node rectangle, as the CPU renderer does, and the light, the reflection model and the cone anti-aliasing are those of `filter_lighting.rs`, with the constants made on the CPU.

An empty graph, or one that does not validate, is left out and the layer shows as if it had no graph.

The tests in `filter_graph.rs` draw the same scene through the CPU renderer and the GPU renderer and compare every pixel. The scene is two rectangles on whole pixels, so the two renderers draw the same layer and only the filter differs. Flood, offset, color matrix, component transfer, composite (all six operators), blend, merge, morphology, tile and displacement match within 6 levels. Turbulence (both kinds, one to four octaves, stitched in a region, with an origin, seed 0) matches within 3, and lighting (diffuse and specular under distant, point, spot and cone lights, in both color spaces, with a flipped scale, in a region, and with a spot that points at itself) within 4. A box blur kernel matches within 2 levels. A blur matches within 40 levels at the worst pixel and 3 on average, from the box approximation. A sharpening kernel matches within 26 levels, because its gain of up to 9 multiplies the one level by which the two renderers draw the layer itself.

## Choosing a renderer

- Use **SVG** for output that has to stay vector, and for text that should use the viewer's own fonts.
- Use the **CPU** rasterizer for PNG and GIF output that needs no special hardware. It covers text, gradients including conic, SDF shapes, splats, layers and all eight effects.
- Use the **GPU** renderer when a scene has shader fills, or when blur on large layers needs speed.

The samples page shows the same set of files through these renderers, and the build report lists the result of each CI run.
