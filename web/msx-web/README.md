# @midmanstudio/msx

MSX scenes in the browser. A WebAssembly build of the MSX crates with a small ES module API: parse `.msx` source, decode compiled scenes, import SVG, and draw to a canvas or as SVG text, with playback for animated scenes.

```js
import { initMsx, MsxScene, MsxPlayer } from '@midmanstudio/msx';

await initMsx();
const scene = await MsxScene.load('scene.msx');   // .msx, compiled, or .svg
new MsxPlayer(scene, document.querySelector('canvas'));
```

Or as an element:

```html
<script type="module" src="@midmanstudio/msx/element"></script>
<msx-view src="scene.msx"></msx-view>
```

Build with `sh scripts/web/build.sh` from the repository root, test with `npm test`, and try `demo/index.html` through any static server. The full guide is `docs/guide/browser.md`.
