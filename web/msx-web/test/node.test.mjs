// web/msx-web/test/node.test.mjs
// Runs the real wasm module in Node: parse, import, render, compile and play
// back time. Build the package first with scripts/web/build.sh.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { before, test } from 'node:test';

import { initMsxSync, MsxGpu, MsxPlayer, MsxScene } from '../src/index.js';

const STILL = `@CONFIG( version -> "1.0.0" )
@DATA(
  scene = { width = 20, height = 10, background = "#00000000" }
  elements::
    { type = "rect", x = 0, y = 0, width = 10, height = 10, style = { fill = #ff0000 } }
)`;

const SVG = `<svg xmlns="http://www.w3.org/2000/svg" width="12" height="8">
  <rect width="12" height="8" fill="#00ff00"/>
  <foreignObject width="1" height="1"/>
</svg>`;

const pixel = (rgba, width, x, y) => Array.from(rgba.slice((y * width + x) * 4, (y * width + x) * 4 + 4));

before(() => {
  initMsxSync(readFileSync(new URL('../pkg/msx_wasm_bg.wasm', import.meta.url)));
});

test('a still scene reports its size and draws its pixels', () => {
  const scene = MsxScene.fromSource(STILL);
  assert.equal(scene.width, 20);
  assert.equal(scene.height, 10);
  assert.equal(scene.animated, false);
  assert.equal(scene.duration, 0);
  const rgba = scene.rgba(0);
  assert.equal(rgba.length, 20 * 10 * 4);
  assert.deepEqual(pixel(rgba, 20, 3, 3), [255, 0, 0, 255]);
  assert.deepEqual(pixel(rgba, 20, 15, 3), [0, 0, 0, 0]);
  assert.match(scene.svg(0), /<svg/);
  scene.free();
});

test('compiled bytes decode to the same scene', () => {
  const scene = MsxScene.fromSource(STILL);
  const bytes = scene.compile();
  assert.deepEqual(Array.from(bytes.slice(0, 4)), [0x4d, 0x53, 0x58, 0x00]);
  const back = MsxScene.fromBinary(bytes);
  assert.deepEqual(Array.from(back.rgba(0)), Array.from(scene.rgba(0)));
  assert.match(back.toSource(), /rect/);
});

test('an SVG document is imported and what it cannot express is reported', () => {
  const scene = MsxScene.fromSvg(SVG);
  assert.equal(scene.width, 12);
  assert.equal(scene.height, 8);
  assert.deepEqual(pixel(scene.rgba(0), 12, 6, 4), [0, 255, 0, 255]);
  assert.ok(Array.isArray(scene.warnings));
});

test('an animated scene changes with time and wraps by its loop mode', () => {
  const source = readFileSync(new URL('../../../examples/anim_color_cycle.msx', import.meta.url), 'utf8');
  const scene = MsxScene.fromSource(source);
  assert.equal(scene.animated, true);
  assert.equal(scene.loopMode, 'loop');
  assert.equal(scene.duration, 3);
  const at = (t) => pixel(scene.rgba(t), scene.width, 50, 60);
  assert.notDeepEqual(at(0), at(1));
  assert.deepEqual(at(0), at(3));
  assert.deepEqual(at(1), at(4));
});

test('broken input is an error and not a trap', () => {
  assert.throws(() => MsxScene.fromSource('not a scene'));
  assert.throws(() => MsxScene.fromBinary(new Uint8Array([1, 2, 3])));
  assert.throws(() => MsxScene.fromSvg('<html/>'));
});

test('draw sizes the canvas and the player advances time frame by frame', () => {
  globalThis.ImageData = class {
    constructor(data, width, height) {
      Object.assign(this, { data, width, height });
    }
  };
  const callbacks = [];
  globalThis.requestAnimationFrame = (cb) => callbacks.push(cb);
  globalThis.cancelAnimationFrame = () => {};
  const puts = [];
  const canvas = { width: 0, height: 0, getContext: () => ({ putImageData: (image) => puts.push(image) }) };

  const still = MsxScene.fromSource(STILL);
  still.draw(canvas, 0);
  assert.deepEqual([canvas.width, canvas.height, puts.length, puts[0].data.length], [20, 10, 1, 800]);

  const source = readFileSync(new URL('../../../examples/anim_color_cycle.msx', import.meta.url), 'utf8');
  const player = new MsxPlayer(MsxScene.fromSource(source), canvas);
  assert.equal(puts.length, 2);
  assert.equal(player.playing, true);
  callbacks.shift()(performance.now() + 500);
  assert.ok(player.time > 0.4 && player.time < 0.6, String(player.time));
  assert.equal(puts.length, 3);
  player.pause();
  assert.equal(player.playing, false);
  player.seek(1);
  assert.equal(player.time, 1);
  assert.equal(puts.length, 4);

  const frozen = new MsxPlayer(still, canvas);
  assert.equal(frozen.playing, false);
});

test('a scene lists its shaders and WebGPU is reported missing in Node', async () => {
  const source = readFileSync(new URL('../../../examples/aurora_emblem.msx', import.meta.url), 'utf8');
  const scene = MsxScene.fromSource(source);
  assert.ok(scene.shaders.includes('shaders/aurora.wgsl'), String(scene.shaders));
  assert.equal(MsxScene.fromSource(STILL).shaders.length, 0);
  assert.equal(MsxGpu.supported, false);
  await assert.rejects(() => MsxGpu.create({}), /no WebGPU/);
});

test("the player draws through a gpu object and refuses renderer 'gpu' without one", () => {
  const scene = MsxScene.fromSource(STILL);
  assert.throws(() => new MsxPlayer(scene, {}, { renderer: 'gpu' }), /gpu option/);
  const drawn = [];
  const gpu = { draw: (s, t) => drawn.push([s, t]) };
  const player = new MsxPlayer(scene, {}, { renderer: 'gpu', gpu });
  assert.equal(drawn.length, 1);
  assert.equal(drawn[0][0], scene);
  player.seek(2);
  assert.deepEqual(drawn[1][1], 2);
});
