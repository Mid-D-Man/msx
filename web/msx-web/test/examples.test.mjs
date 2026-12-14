// web/msx-web/test/examples.test.mjs
// Every example, and every SVG next to the examples, through the real wasm
// module in Node: parse or import, render, compile and decode again, and SVG
// output. Build the package first with scripts/web/build.sh.
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { before, test } from 'node:test';

import { initMsxSync, MsxScene } from '../src/index.js';

const EXAMPLES = new URL('../../../examples/', import.meta.url);

before(() => {
  initMsxSync(readFileSync(new URL('../pkg/msx_wasm_bg.wasm', import.meta.url)));
});

const index = JSON.parse(readFileSync(new URL('index.json', EXAMPLES), 'utf8'));
const hidden = new Set(index.hidden ?? []);
const sources = readdirSync(EXAMPLES)
  .filter((f) => f.endsWith('.msx') && !hidden.has(f))
  .map((f) => ({ name: f, make: () => MsxScene.fromSource(readFileSync(new URL(f, EXAMPLES), 'utf8')) }));
const svgs = readdirSync(new URL('svg/', EXAMPLES))
  .filter((f) => f.endsWith('.svg'))
  .map((f) => ({ name: `svg/${f}`, make: () => MsxScene.fromSvg(readFileSync(new URL(`svg/${f}`, EXAMPLES), 'utf8')) }));

const same = (a, b) => a.length === b.length && a.every((v, i) => v === b[i]);

for (const { name, make } of [...sources, ...svgs]) {
  test(`${name}: renders, survives compile and decode, and writes SVG`, () => {
    const scene = make();
    assert.ok(scene.width > 0 && scene.height > 0, 'has a size');
    const rgba = scene.rgba(0);
    assert.equal(rgba.length, scene.width * scene.height * 4);

    const back = MsxScene.fromBinary(scene.compile());
    assert.deepEqual(back.warnings, [], 'the binary reader skipped nothing');
    assert.ok(same(rgba, back.rgba(0)), 'the compiled scene renders the same pixels');
    if (scene.animated) {
      const t = scene.duration / 2;
      assert.ok(same(scene.rgba(t), back.rgba(t)), 'and the same pixels in the middle of the timeline');
    }
    assert.match(scene.svg(0), /<svg/);
    back.free();
    scene.free();
  });
}

test('the example index lists files that exist', () => {
  const files = new Set(readdirSync(EXAMPLES));
  for (const e of index.examples) assert.ok(files.has(e.file), `${e.file} is in examples/`);
});
