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

The canvas path is the default because the CPU renderer draws signed distance fields, splats, conic gradients and all eight layer effects, which the SVG renderer leaves out. Shader fills draw their `fallback_color` in both, since the WGSL shaders need the GPU renderer. A WebGPU path is not part of the package yet. See [Rendering backends](rendering-backends.md) for the full matrix.

`t` is elapsed time in seconds, not a position in the timeline. The loop mode of the scene wraps or reverses it, so a player only has to keep a clock.

## The API

| Member | Meaning |
|---|---|
| `initMsx(source?)` | Loads the module once. With no argument the `.wasm` file is fetched from beside the glue code |
| `initMsxSync(bytes)` | Loads the module from bytes, for Node and tests |
| `MsxScene.fromSource(text)` | Parses `.msx` source |
| `MsxScene.fromBinary(bytes)` | Decodes the output of `msx compile` |
| `MsxScene.fromSvg(text)` | Imports an SVG document. `warnings` lists what the importer could not express |
| `MsxScene.load(url)` | Fetches a URL and picks the reader from the content: compiled scenes start with the bytes `MSX\0`, SVG with `<`, anything else is source |
| `width`, `height`, `duration`, `animated`, `loopMode`, `warnings` | Read only properties |
| `svg(t)`, `rgba(t)`, `imageData(t)`, `draw(target, t)` | Frames. `draw` accepts a canvas, an offscreen canvas or a 2D context and resizes a canvas to the scene |
| `toSource()`, `compile()` | The scene as `.msx` text or as compressed binary |
| `free()` | Releases the scene held in the module |
| `new MsxPlayer(scene, target, options)` | Plays into a canvas or, with `renderer: 'svg'`, into an element. Options are `speed`, `loop`, `autoplay` and `onframe` |
| `<msx-view>` | Attributes `src`, `renderer`, `speed`, `loop` and `paused`. Fires `msx-load` and `msx-error` |

## The wasm crate

`web/msx-wasm` has two groups of exports. The functions in `lib.rs` (`render_scene`, `render_and_inspect`, `import_svg`, `compile_source`, `render_frame`, `local_time`, `init_panic_hook`) feed the site playground, and keep one scene in a thread local. They are unchanged.

`src/handle.rs` adds the class `MsxScene` for the package. Each object owns its scene, so a page can hold any number of them and every method works on that scene alone. The constructors (`fromSource`, `fromBinary`, `fromSvg`) return errors as plain strings. `rgba` runs the scene through `msx_anim::resolve_at_time`, rasterizes it with `msx_render_cpu::render_to_pixmap`, and converts the premultiplied pixels to straight alpha, which is what `ImageData` expects. A canvas above 64 million pixels is refused with an error and not a panic.

## The JavaScript package

`src/index.js` wraps the generated class so that the module is loaded once through `initMsx` and so that the public API does not depend on the glue code names. `MsxScene` keeps the wasm object in a private field.

`MsxPlayer` renders the first frame at once, and starts a `requestAnimationFrame` loop only for a scene with keyframes. The elapsed time is the sum of frame deltas times `speed`. With `loop: false` the player clamps to the duration and stops on the last frame. `seek` draws the frame at the given time without starting the clock.

`src/element.js` defines `<msx-view>`. It ignores a result that arrives after `src` changed, and frees the scene it replaces.

## Testing

`web/msx-web/test/node.test.mjs` loads the real module in Node and checks the size and pixels of a still scene, a compile and decode roundtrip, an SVG import, the loop wrapping of an animated example, error handling for broken input, and `draw` and `MsxPlayer` against a stubbed canvas and frame clock. Nothing here has run in a real browser yet, so the canvas, `ImageData` and custom element code is only checked through the stubs.

## Fixes and Problems

- `msx-wasm` had never been compiled when this package was added. It built for `wasm32-unknown-unknown` with rustc 1.97 and wasm-bindgen 0.2.130 without source changes.
- A `wasm-opt` pass with older binaryen releases produces a module that fails to compile in V8. The build script leaves it off by default.
- The package is not published to npm. The version follows the workspace.
- The GPU renderer has no browser path. WebGPU playback, shader fills in the browser and a worker based renderer are open.
