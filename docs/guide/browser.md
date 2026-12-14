# Browser package

MSX runs in a web page through a WebAssembly build of the same crates the command line uses. The package `@midmanstudio/msx` (source in `web/msx-web`) wraps that module in a small ES module API: it parses `.msx` source, decodes compiled scenes, imports SVG, and draws a frame to a canvas or as SVG text. A scene with keyframes plays through a player object or a custom element.

```html
<script type="module" src="@midmanstudio/msx/element"></script>
<msx-view src="scene.msx"></msx-view>
```

```js
import { initMsx, MsxScene, MsxPlayer } from '@midmanstudio/msx';

await initMsx();
const scene = await MsxScene.load('scene.msx');
new MsxPlayer(scene, document.querySelector('canvas'));
```

## Building

`scripts/web/build.sh` builds the module and writes the glue code to `web/msx-web/pkg`. It needs a Rust toolchain with the `wasm32-unknown-unknown` target and the `wasm-bindgen` CLI at the version `Cargo.lock` pins for the `wasm-bindgen` crate. The script stops with the exact install line when the two differ. The workflow `.github/workflows/web-package.yml` builds the package, runs `npm test` in `web/msx-web` and uploads the packed tarball.

The optimized module is about 6.5 MB, or 2.0 MB gzipped. The embedded Noto Sans faces, the importer and the CPU rasterizer account for most of it. Setting `WASM_OPT=1` also runs `wasm-opt`, which saves about 7 percent of the gzipped size. It is off by default because binaryen 108 and 132 both produced a module that Node refused to load when run with `--all-features`, so any optimized build needs `npm test` before it ships.

## What the package draws

| Call | Renderer | Output |
|---|---|---|
| `scene.rgba(t)`, `scene.draw(canvas, t)`, `MsxPlayer` with `renderer: 'canvas'` | CPU | RGBA pixels, straight alpha |
| `scene.svg(t)`, `MsxPlayer` with `renderer: 'svg'` | SVG | SVG text |
| `MsxGpu.draw(scene, t)`, `MsxPlayer` with `renderer: 'gpu'` | GPU, through WebGPU | Pixels on the canvas of the `MsxGpu` |

The canvas path is the default because the CPU renderer draws signed distance fields, splats, conic gradients and all eight layer effects, which the SVG renderer leaves out. Shader fills draw their `fallback_color` in both, since the WGSL shaders need the GPU renderer. That renderer is the third path, `MsxGpu`, described under [WebGPU](#webgpu). See [Rendering backends](rendering-backends.md) for the full matrix.

`t` is elapsed time in seconds, not a position in the timeline. The loop mode of the scene wraps or reverses it, so a player only has to keep a clock.

## The API

| Member | Meaning |
|---|---|
| `initMsx(source?)` | Loads the module once. With no argument the `.wasm` file is fetched from beside the glue code |
| `initMsxSync(bytes)` | Loads the module from bytes, for Node and tests |
| `MsxScene.fromSource(text)` | Parses `.msx` source |
| `MsxScene.fromBinary(bytes)` | Decodes the output of `msx compile`. `warnings` lists the records a reader of this version skipped because it does not know them |
| `MsxScene.fromSvg(text)` | Imports an SVG document. `warnings` lists what the importer could not express |
| `MsxScene.load(url)` | Fetches a URL and picks the reader from the content: compiled scenes start with the bytes `MSX\0`, SVG with `<`, anything else is source |
| `width`, `height`, `duration`, `animated`, `loopMode`, `warnings`, `shaders` | Read only properties. `shaders` lists the `source_ref` of each shader the scene defines |
| `svg(t)`, `rgba(t)`, `imageData(t)`, `draw(target, t)` | Frames. `draw` accepts a canvas, an offscreen canvas or a 2D context and resizes a canvas to the scene |
| `toSource()`, `compile()` | The scene as `.msx` text or as compressed binary |
| `free()` | Releases the scene held in the module |
| `MsxGpu.supported`, `MsxGpu.create(canvas)` | Whether the browser has WebGPU, and a canvas bound to the GPU renderer. `create` rejects when WebGPU is missing or refuses |
| `MsxGpu.antialias` | Whether the edges of shapes and text are drawn with four samples per pixel. True by default |
| `gpu.addShader(path, wgsl)`, `gpu.loadShaders(scene, baseUrl)`, `gpu.draw(scene, t)` | Hand over shader source, fetch the shaders of a scene, draw a frame |
| `new MsxPlayer(scene, target, options)` | Plays into a canvas or, with `renderer: 'svg'`, into an element, or with `renderer: 'gpu'` and a `gpu` option, through an `MsxGpu`. Options are `speed`, `loop`, `autoplay` and `onframe` |
| `<msx-view>` | Attributes `src`, `renderer` (`canvas`, `svg` or `gpu`), `speed`, `loop` and `paused`. Fires `msx-load`, `msx-error` and, when `gpu` was asked for and not available, `msx-fallback` |

## The wasm crate

`web/msx-wasm` has two groups of exports. The functions in `lib.rs` (`render_scene`, `render_and_inspect`, `import_svg`, `compile_source`, `render_frame`, `local_time`, `init_panic_hook`) feed the site playground, and keep one scene in a thread local. They are unchanged.

`src/handle.rs` adds the class `MsxScene` for the package. Each object owns its scene, so a page can hold any number of them and every method works on that scene alone. The constructors (`fromSource`, `fromBinary`, `fromSvg`) return errors as plain strings. `rgba` runs the scene through `msx_anim::resolve_at_time`, rasterizes it with `msx_render_cpu::render_to_pixmap`, and converts the premultiplied pixels to straight alpha, which is what `ImageData` expects. A canvas above 64 million pixels is refused with an error and not a panic.

## The JavaScript package

`src/index.js` wraps the generated class so that the module is loaded once through `initMsx` and so that the public API does not depend on the glue code names. `MsxScene` keeps the wasm object in a private field.

`MsxPlayer` renders the first frame at once, and starts a `requestAnimationFrame` loop only for a scene with keyframes. The elapsed time is the sum of frame deltas times `speed`. With `loop: false` the player clamps to the duration and stops on the last frame. `seek` draws the frame at the given time without starting the clock.

`src/element.js` defines `<msx-view>`. It ignores a result that arrives after `src` changed, and frees the scene it replaces.

## WebGPU

`MsxGpu` binds a canvas to `msx-render-gpu`, the same renderer the command line uses, through the browser's WebGPU. It exists because the shader fills in a scene are WGSL, and only this renderer runs them. `src/gpu.rs` in the wasm crate builds it, and only the browser build has it.

`create` asks for the WebGPU backend, makes a surface from the canvas, requests an adapter that can present to it, and configures the surface as `rgba8unorm`, the format the renderer draws in. It rejects, with a message, when the browser has no WebGPU, no adapter, or a canvas that cannot take that format. `draw` renders the frame into a texture of the renderer and copies that texture to the surface, so nothing is read back to the CPU. A browser could not wait for a read back, which is why the renderer gained `render_to_frame`, `new_async` and `from_device` next to the blocking calls the command line uses.

A scene names its shaders by `source_ref`, a path relative to the `.msx` file, and a browser has no files for the renderer to read. `register_shader_source` in the GPU crate is a table the renderer consults before the file system, keyed by the resolved path. `MsxScene.shaders` lists the paths a scene needs, `gpu.loadShaders(scene, baseUrl)` fetches each one relative to `baseUrl` and registers it, and `gpu.addShader` registers one by hand. A shader that was never registered paints its `fallback_color`.

A canvas that has given out a WebGPU context cannot give a 2D context, so the code that falls back to the CPU needs a new canvas. `<msx-view renderer="gpu">` does that and fires `msx-fallback` with the reason. Code that uses `MsxGpu` directly does the same by hand.

The GPU filter graph (see [The GPU filter graph](rendering-backends.md#the-gpu-filter-graph)) runs in the browser too, with every node.

## Testing

`web/msx-web/test/node.test.mjs` loads the real module in Node and checks the size and pixels of a still scene, a compile and decode roundtrip, an SVG import, the loop wrapping of an animated example, error handling for broken input, and `draw` and `MsxPlayer` against a stubbed canvas and frame clock. The WebGPU wrapper is tested for what Node can show: `MsxGpu.supported` is false, `create` rejects, and the player calls `draw` on a stand in object. The GPU renderer behind it passes its own suite natively, including a shader that comes from `register_shader_source` with no file on disk. Node cannot run the canvas, `ImageData`, custom element and WebGPU code, so those are checked through stubs and by the fact that the module compiles for `wasm32-unknown-unknown`, and by the device lab below on a real browser.

## The device lab

`web/msx-web/lab` is a page that runs the package through a battery of checks in whatever browser opens it, and reports what happened on the screen and as text to copy or share. `scripts/lab/stage.sh <dir>` lays it out as a static site next to the package and the examples, and two workflows start from that: `web-lab.yml` publishes the site, so a phone opens it in its own browser, and `android.yml` packs it into an app, see [Android app](android.md).

The page checks, in order:

- **Device**: user agent, secure context, screen, cores, memory, WebAssembly features, and for WebGPU the adapter vendor and description, features, key limits and the preferred canvas format.
- **Module**: that the wasm loads and starts, and how long it takes.
- **WebGPU**: that `MsxGpu.create` gives a renderer, or why not.
- **Every example** in `examples/index.json`, each as one line: parse time, CPU render time, a compile and decode roundtrip that must render the same pixels as the source, the SVG output decoded by the browser itself, and, with WebGPU, the GPU frame read back into a canvas and compared with the CPU frame (mean level difference and share of changed pixels). Shader scenes are reported but not judged, since the CPU draws their fallback color.
- **Animation**: that a frame at the middle of the timeline differs from the first.
- **`<msx-view>`**: that the element loads and draws, and with `renderer="gpu"` whether it used WebGPU or fell back.

`scripts/lab/headless.py <staged dir>` runs the same page in headless Firefox through Selenium and exits with an error when a test fails, so the canvas, SVG, custom element and roundtrip code runs in a real browser engine without a device. Firefox on Linux has no WebGPU, so the WebGPU rows are skipped there. `web-lab.yml` runs it before it publishes anything and uploads the report.

A preview below the tests shows one example on the CPU canvas, as SVG and on WebGPU side by side, with a time slider, play, and a switch for GPU antialiasing. The report has no pass or fail for the device itself; a `WARN` means the page worked but something differed, a `FAIL` means it did not.

## Fixes and Problems

- `msx-wasm` had never been compiled when this package was added. It built for `wasm32-unknown-unknown` with rustc 1.97 and wasm-bindgen 0.2.130 without source changes.
- A `wasm-opt` pass with older binaryen releases produces a module that fails to compile in V8. The build script leaves it off by default.
- The package is not published to npm. The version follows the workspace.
- The WebGPU path has never run in a browser. It builds, and the pieces it uses are tested natively, but surface creation, the format choice and the copy to the canvas are untried. If `MsxGpu.create` fails, the element falls back to the CPU canvas.
- The WebGPU backend of wgpu needs the `web_sys_unstable_apis` cfg, which `scripts/web/build.sh` sets in `RUSTFLAGS`.
- A worker based renderer is open.
- The device lab is the first thing that runs the canvas, custom element and WebGPU code in a real browser. Its results on real devices are not recorded here yet.
