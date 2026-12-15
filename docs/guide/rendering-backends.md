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
| Stroke dashes, caps, joins and miter limit | yes | yes | yes, see "GPU strokes" below |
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
| Layer effects | all eight | all eight | all eight |
| Layer `clip` | not enforced | not documented | not documented |
| Layer `clip_path` | `clipPath` element | antialiased mask | antialiased mask texture |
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
- Text is drawn from the same embedded Noto Sans outlines as on the CPU renderer. Shape and text edges are antialiased with four samples per pixel, see "GPU edge antialiasing" below.
- A shader fill runs for real on shapes, SDF nodes, splats and shapes inside layers. Shader strokes fall back to the flat color, and a shape's `opacity` is not multiplied into the shader output.
- When the shader file cannot be read, the GPU renderer paints `fallback_color` and prints a line on the standard error stream.
- Layers composite in an isolated buffer with all twelve blend modes, and every effect runs. The shadows and the glows run as filter graphs, see "GPU shadows and glows" below.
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

### Golden images

`tests/golden/png` holds what the CPU renderer draws for each frozen source in `tests/golden/source`, at the canvas size and at time zero. `render/msx-render-cpu/tests/golden.rs` renders every source again and compares straight RGBA pixels. A pixel counts as changed when a channel moves by more than 3 levels, and an image fails when more than 0.1 percent of its pixels changed. The failure lists each image with its changed pixel count and the largest change. `render/msx-render-gpu/tests/golden.rs` draws the same sources on the GPU and compares them with these images, except the shader scenes, whose CPU picture is a fallback color. A picture fails when the mean difference per channel passes 3 levels; the largest today is about 1.1. It skips when there is no GPU adapter, and runs on software Vulkan in CI. A deliberate rendering change is accepted with `MSX_BLESS=1 cargo test -p msx-render-cpu --test golden`, which rewrites the images. The sources load files such as images relative to `tests/golden/source`, so `tests/golden/source/assets` holds a copy of what they reference. Shaders draw their fallback color on the CPU, so the shader files are not copied.

### GPU edge antialiasing

Shapes, text and shader filled shapes are tessellated into triangles, and a triangle edge on a single sample target is either in or out of a pixel. The passes that draw this geometry therefore draw into a four sample scratch texture and resolve it into the target. A pass that starts from a picture already on the target first copies it into every sample, so pixels no shape touches come back unchanged and only the edges get partial coverage. A pass that clears the target and has nothing to draw stays a plain pass.

The same passes draw the shapes of a layer, so layer buffers, `clip_path` masks and the root target all get soft edges. SDF nodes and splats already shade their own edges, an image is a textured rectangle, and layer composites cover whole pixels, so none of those use samples. The shader fill pass of an SDF node or a splat draws into a scratch color target and also stays single sample.

`GpuRenderer::set_antialiasing(false)` turns it off, `msx rasterize-gpu --no-antialias` and `msx animate-gpu --no-antialias` do the same from the command line, and `MsxGpu.antialias = false` in the browser package. Each multisampled pass costs one copy of the target into the scratch texture and four samples of fill, which is why a scene with many separate runs of shapes is where it shows. The tests in `msaa.rs` check that edges get partial pixels, that pixels away from an edge do not change, that a later pass keeps what an earlier one drew, that a shader filled shape is softened too, and that the result is closer to the CPU picture than the hard edged one.

### GPU strokes

Lyon strokes whole paths with a width, caps, a join and a miter limit, and `vector.rs` hands it all four from the style: `stroke_linecap`, `stroke_linejoin` and `stroke_miterlimit` (default 4). Until version 51 it set only the width, so every GPU stroke was a butt capped, mitered solid line, and the dashed and round capped strokes in an example looked plain next to the CPU picture.

Lyon has no dashes, so `dash.rs` cuts the path into them first. It measures each subpath with `PathMeasurements`, walks the pattern along it from `stroke_dashoffset`, and copies each dash out as a piece of the path with `split_range`, so the pieces keep their curves and get the caps and joins of the style. As in SVG the pattern starts again at each subpath, an odd list is repeated to make it even, and a negative entry or a list of zeros leaves the stroke solid. A zero length dash becomes a tiny sliver along the path, which a round cap turns into a dot and a square cap into a square. A path that would need more than 20000 dashes keeps the first 20000 and is solid after that.

Lyon compares half the miter length with the limit, so the GPU passes half of the SVG value, and lyon refuses a limit under 1. A limit under 2 therefore acts as 2: only joins whose ratio lies between the two come out mitered where SVG would bevel them.

The CPU renderer repeats an odd dash list too. It did not before version 51, because tiny-skia refuses an odd list and the stroke was drawn solid. tiny-skia also measures the length of a curve coarsely, so on a dashed circle a dash can sit up to a pixel from the angle where the GPU puts it, and the GPU one is the exact one.

### GPU shadows and glows

`shadow_graph.rs` turns `drop_shadow`, `inner_shadow`, `outer_glow` and `inner_glow` into filter graphs that follow the steps of the CPU effects, in sRGB, and the GPU runs them on the graph pipeline:

- `drop_shadow`: the layer alpha moved by the offset, rounded to whole pixels as on the CPU, filled with the color at the effect opacity, blurred, and the layer merged over it.
- `outer_glow`: the layer alpha filled with the color, dilated by the spread rounded to whole pixels when the spread is above zero, blurred, and the layer merged over it.
- `inner_shadow`: one minus the layer alpha, moved by the offset (what moves in from outside the layer is transparent), blurred, filled with the color, kept where the layer has alpha, and merged over the layer.
- `inner_glow`: as `inner_shadow` without the offset.

A blur radius of zero adds no blur node. The tests in `shadow_graph.rs` draw each effect through both renderers and compare every pixel. Without a blur the pictures match within 1 level. With a blur they differ by up to 5 levels at the soft edges, because the CPU blurs with three box passes from a deviation of 2 up while the GPU uses a true Gaussian. The graph dilation window runs from the radius before a pixel to one less after it, while the CPU dilation is the same on both sides, so the glow adds a dilation by one and a move back by one pixel to match it. At the right and bottom edges of the canvas that move leaves one transparent row.

## Choosing a renderer

- Use **SVG** for output that has to stay vector, and for text that should use the viewer's own fonts.
- Use the **CPU** rasterizer for PNG and GIF output that needs no special hardware. It covers text, gradients including conic, SDF shapes, splats, layers and all eight effects.
- Use the **GPU** renderer when a scene has shader fills, or when blur on large layers needs speed.

The samples page shows the same set of files through these renderers, and the build report lists the result of each CI run.
