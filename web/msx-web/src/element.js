// web/msx-web/src/element.js
// ============================================================================
// NOTICE: Full documentation, design decisions, and fix history for this file
// live in docs/guide/browser.md, section "The JavaScript package"
// ============================================================================
import { initMsx, MsxGpu, MsxScene, MsxPlayer } from './index.js';

/**
 * `<msx-view src="scene.msx">` draws a scene and plays its animation.
 * `src` may be a compiled scene, `.msx` source or an SVG file. Attributes:
 * `renderer` (`canvas`, `svg` or `gpu`), `speed`, `loop` (`false` to stop at
 * the end) and `paused`. With `gpu` the element falls back to `canvas` when
 * WebGPU is not there, and says so in a `msx-fallback` event.
 */
export class MsxView extends HTMLElement {
  static observedAttributes = ['src', 'renderer', 'speed', 'loop', 'paused'];

  #player = null;
  #scene = null;
  #token = 0;

  connectedCallback() {
    this.#load();
  }

  disconnectedCallback() {
    this.#player?.dispose();
    this.#player = null;
  }

  attributeChangedCallback() {
    if (this.isConnected) this.#load();
  }

  get scene() {
    return this.#scene;
  }

  get player() {
    return this.#player;
  }

  async #load() {
    const token = ++this.#token;
    const src = this.getAttribute('src');
    if (!src) return;
    try {
      await initMsx();
      const scene = await MsxScene.load(new URL(src, document.baseURI));
      if (token !== this.#token) {
        scene.free();
        return;
      }
      this.#player?.dispose();
      this.#scene?.free();
      this.#scene = scene;
      const wanted = this.getAttribute('renderer');
      let renderer = wanted === 'svg' ? 'svg' : 'canvas';
      let target = document.createElement(renderer === 'svg' ? 'div' : 'canvas');
      let gpu = null;
      if (wanted === 'gpu') {
        try {
          gpu = await MsxGpu.create(target);
          await gpu.loadShaders(scene, new URL(src, document.baseURI));
          renderer = 'gpu';
        } catch (reason) {
          // A canvas that was handed to WebGPU cannot give a 2D context, so start over.
          gpu = null;
          target = document.createElement('canvas');
          this.dispatchEvent(new CustomEvent('msx-fallback', { detail: reason }));
        }
        if (token !== this.#token) {
          scene.free();
          return;
        }
      }
      this.replaceChildren(target);
      this.#player = new MsxPlayer(scene, target, {
        renderer,
        gpu,
        speed: Number(this.getAttribute('speed') ?? 1) || 1,
        loop: this.getAttribute('loop') !== 'false',
        autoplay: !this.hasAttribute('paused'),
      });
      this.dispatchEvent(new CustomEvent('msx-load', { detail: scene }));
    } catch (error) {
      this.dispatchEvent(new CustomEvent('msx-error', { detail: error }));
      this.textContent = String(error);
    }
  }
}

if (!customElements.get('msx-view')) customElements.define('msx-view', MsxView);
