// web/msx-web/src/index.d.ts

/** Loads the wasm module once. Pass a URL, a `Response` or the bytes to load it from elsewhere. */
export function initMsx(source?: string | URL | Request | Response | BufferSource | WebAssembly.Module): Promise<void>;

/** Loads the wasm from bytes already in memory, for Node and for tests. */
export function initMsxSync(bytes: BufferSource | WebAssembly.Module): void;

export type LoopMode = 'once' | 'loop' | 'ping_pong';

export class MsxScene {
  static fromSource(source: string): MsxScene;
  static fromBinary(bytes: Uint8Array | ArrayBuffer): MsxScene;
  static fromSvg(svg: string): MsxScene;
  /** Fetches a URL and reads it as a compiled scene, `.msx` source or SVG, by its content. */
  static load(url: string | URL, options?: RequestInit): Promise<MsxScene>;

  readonly width: number;
  readonly height: number;
  /** Timeline length in seconds, 0 for a still scene. */
  readonly duration: number;
  readonly animated: boolean;
  readonly loopMode: LoopMode;
  /** What the SVG importer could not express, or the records a binary reader skipped. */
  readonly warnings: string[];
  /** The `source_ref` of each shader the scene defines, as written. */
  readonly shaders: string[];

  /** The frame at `t` seconds as SVG text. */
  svg(t?: number): string;
  /** The frame at `t` seconds as straight alpha RGBA, from the CPU renderer. */
  rgba(t?: number): Uint8ClampedArray;
  imageData(t?: number): ImageData;
  /** Draws the frame at `t` seconds. A canvas is resized to the scene. */
  draw(target: HTMLCanvasElement | OffscreenCanvas | CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D, t?: number): void;
  toSource(): string;
  compile(): Uint8Array;
  free(): void;
}

/**
 * A canvas drawn by the GPU renderer through WebGPU, with shader fills. The canvas must not
 * have another context.
 */
export class MsxGpu {
  /** Whether this browser has WebGPU at all. It can still fail to give an adapter. */
  static readonly supported: boolean;
  /** Rejects when WebGPU is missing or refuses, so the caller can use the CPU instead. */
  static create(canvas: HTMLCanvasElement): Promise<MsxGpu>;
  /** Whether the edges of shapes and text are antialiased. On by default. */
  antialias: boolean;
  /** Gives the renderer the WGSL of one shader, under the `source_ref` the scene uses. */
  addShader(path: string, wgsl: string): void;
  /** Fetches every shader of the scene, relative to `baseUrl`, and adds it. */
  loadShaders(scene: MsxScene, baseUrl?: string | URL): Promise<void>;
  /** Draws the frame at `t` seconds, and resizes the canvas to the scene. */
  draw(scene: MsxScene, t?: number): void;
  free(): void;
}

export interface MsxPlayerOptions {
  /** `canvas` draws everything the CPU renderer does, `svg` fills the element with SVG, `gpu` draws into the canvas of `gpu`. */
  renderer?: 'canvas' | 'svg' | 'gpu';
  /** Needed for `renderer: 'gpu'`. */
  gpu?: MsxGpu | null;
  speed?: number;
  loop?: boolean;
  autoplay?: boolean;
  onframe?: ((elapsed: number) => void) | null;
}

export class MsxPlayer {
  constructor(scene: MsxScene, target: HTMLCanvasElement | HTMLElement, options?: MsxPlayerOptions);
  readonly time: number;
  readonly playing: boolean;
  play(): void;
  pause(): void;
  /** Jumps to `t` seconds of elapsed time and draws that frame. */
  seek(t: number): void;
  dispose(): void;
}
