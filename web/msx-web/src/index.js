// web/msx-web/src/index.js
// ============================================================================
// NOTICE: Full documentation, design decisions, and fix history for this file
// live in docs/guide/browser.md, section "The JavaScript package"
// ============================================================================
import init, { initSync, MsxScene as RawScene, init_panic_hook } from '../pkg/msx_wasm.js';

const MAGIC = [0x4d, 0x53, 0x58, 0x00];

let ready = null;

/**
 * Loads the wasm module once. With no argument the module is fetched from the
 * place `pkg/msx_wasm_bg.wasm` sits next to the glue code, which suits a
 * static server and most bundlers. Pass a URL, a `Response` or the bytes to
 * load it from somewhere else.
 */
export function initMsx(source) {
  if (!ready) {
    const arg = source === undefined ? undefined : { module_or_path: source };
    ready = init(arg).then(() => init_panic_hook());
  }
  return ready;
}

/** Loads the wasm from bytes already in memory, for Node and for tests. */
export function initMsxSync(bytes) {
  initSync({ module: bytes });
  init_panic_hook();
  ready = Promise.resolve();
}

function isBinary(bytes) {
  return bytes.length >= 4 && MAGIC.every((b, i) => bytes[i] === b);
}

/** A parsed scene. Make one with `fromSource`, `fromBinary`, `fromSvg` or `load`. */
export class MsxScene {
  #raw;

  constructor(raw) {
    this.#raw = raw;
  }

  static fromSource(source) {
    return new MsxScene(RawScene.fromSource(source));
  }

  static fromBinary(bytes) {
    return new MsxScene(RawScene.fromBinary(bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes)));
  }

  static fromSvg(svg) {
    return new MsxScene(RawScene.fromSvg(svg));
  }

  /** Fetches a URL and reads it as a compiled scene, `.msx` source or SVG, by its content. */
  static async load(url, options) {
    const response = await fetch(url, options);
    if (!response.ok) throw new Error(`${url}: ${response.status} ${response.statusText}`);
    const bytes = new Uint8Array(await response.arrayBuffer());
    if (isBinary(bytes)) return MsxScene.fromBinary(bytes);
    const text = new TextDecoder().decode(bytes);
    return text.trimStart().startsWith('<') ? MsxScene.fromSvg(text) : MsxScene.fromSource(text);
  }

  get width() {
    return this.#raw.width;
  }

  get height() {
    return this.#raw.height;
  }

  /** Timeline length in seconds, 0 for a still scene. */
  get duration() {
    return this.#raw.duration;
  }

  get animated() {
    return this.#raw.animated;
  }

  /** `once`, `loop` or `ping_pong`. */
  get loopMode() {
    return this.#raw.loopMode;
  }

  /** What the SVG importer could not express. */
  get warnings() {
    return this.#raw.warnings;
  }

  /** The frame at `t` seconds as SVG text. */
  svg(t = 0) {
    return this.#raw.svg(t);
  }

  /** The frame at `t` seconds as straight alpha RGBA, from the CPU renderer. */
  rgba(t = 0) {
    return this.#raw.rgba(t);
  }

  imageData(t = 0) {
    return new ImageData(this.rgba(t), this.width, this.height);
  }

  /**
   * Draws the frame at `t` seconds. The target is a canvas, an offscreen
   * canvas or a 2D context, and a canvas is resized to the scene.
   */
  draw(target, t = 0) {
    const canvas = typeof target.getContext === 'function' ? target : target.canvas;
    if (canvas.width !== this.width) canvas.width = this.width;
    if (canvas.height !== this.height) canvas.height = this.height;
    const ctx = typeof target.getContext === 'function' ? target.getContext('2d') : target;
    ctx.putImageData(this.imageData(t), 0, 0);
  }

  /** The scene as `.msx` source text. */
  toSource() {
    return this.#raw.toSource();
  }

  /** The scene as compressed binary, a `Uint8Array`. */
  compile() {
    return this.#raw.compile();
  }

  /** Frees the memory the scene holds in the wasm module. */
  free() {
    this.#raw.free();
  }
}

/**
 * Plays a scene into a canvas (`renderer: 'canvas'`, the default, which draws
 * everything the CPU renderer does) or into an element as SVG (`'svg'`).
 */
export class MsxPlayer {
  #scene;
  #target;
  #renderer;
  #speed;
  #loop;
  #onframe;
  #elapsed = 0;
  #last = 0;
  #raf = 0;
  #playing = false;

  constructor(scene, target, { renderer = 'canvas', speed = 1, loop = true, autoplay = true, onframe = null } = {}) {
    this.#scene = scene;
    this.#target = target;
    this.#renderer = renderer;
    this.#speed = speed;
    this.#loop = loop;
    this.#onframe = onframe;
    this.#render();
    if (autoplay && scene.animated) this.play();
  }

  get time() {
    return this.#elapsed;
  }

  get playing() {
    return this.#playing;
  }

  play() {
    if (this.#playing || !this.#scene.animated) return;
    this.#playing = true;
    this.#last = performance.now();
    this.#raf = requestAnimationFrame(this.#tick);
  }

  pause() {
    this.#playing = false;
    cancelAnimationFrame(this.#raf);
  }

  /** Jumps to `t` seconds of elapsed time and draws that frame. */
  seek(t) {
    this.#elapsed = Math.max(0, t);
    this.#render();
  }

  dispose() {
    this.pause();
  }

  #tick = (now) => {
    if (!this.#playing) return;
    this.#elapsed += ((now - this.#last) / 1000) * this.#speed;
    this.#last = now;
    const end = this.#scene.duration;
    if (!this.#loop && end > 0 && this.#elapsed >= end) {
      this.#elapsed = end;
      this.#playing = false;
    }
    this.#render();
    if (this.#playing) this.#raf = requestAnimationFrame(this.#tick);
  };

  #render() {
    if (this.#renderer === 'svg') {
      this.#target.innerHTML = this.#scene.svg(this.#elapsed);
    } else {
      this.#scene.draw(this.#target, this.#elapsed);
    }
    if (this.#onframe) this.#onframe(this.#elapsed);
  }
}
