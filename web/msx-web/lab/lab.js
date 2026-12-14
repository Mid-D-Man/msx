// web/msx-web/lab/lab.js
// ============================================================================
// NOTICE: Full documentation for this file lives in docs/guide/browser.md,
// section "The device lab"
// ============================================================================
import { initMsx, MsxGpu, MsxScene } from '../msx-web/src/index.js';
import '../msx-web/src/element.js';

const $ = (id) => document.getElementById(id);
const EXAMPLES = new URL('../examples/', import.meta.url);

// A pixel counts as changed past this many levels in any channel.
const CHANGED = 24;
// GPU against CPU, mean level difference per channel. Shader scenes are only reported.
const GPU_WARN = 3;
const GPU_FAIL = 8;

const report = { env: null, results: [] };

function add(status, name, note = '') {
  report.results.push({ status, name, note });
  const row = document.createElement('div');
  row.className = status;
  row.innerHTML = '<span class="tag"></span><span class="name"></span><span class="note"></span>';
  row.children[0].textContent = status.toUpperCase();
  row.children[1].textContent = name;
  row.children[2].textContent = note;
  $('results').appendChild(row);
}

const ms = (t) => `${(performance.now() - t).toFixed(1)} ms`;

async function guard(name, fn) {
  try {
    await fn();
  } catch (error) {
    add('fail', name, String(error?.stack ?? error).split('\n').slice(0, 3).join(' | '));
  }
}

function probe(bytes) {
  try {
    return WebAssembly.validate(new Uint8Array(bytes));
  } catch {
    return false;
  }
}

async function environment() {
  const env = {
    userAgent: navigator.userAgent,
    page: location.href,
    secureContext: isSecureContext,
    crossOriginIsolated: typeof crossOriginIsolated === 'boolean' ? crossOriginIsolated : 'n/a',
    screen: `${screen.width}x${screen.height} at ${devicePixelRatio}x`,
    viewport: `${innerWidth}x${innerHeight}`,
    cores: navigator.hardwareConcurrency ?? 'n/a',
    memoryGB: navigator.deviceMemory ?? 'n/a',
    wasm: typeof WebAssembly === 'object',
    wasmBulkMemory: probe([0, 97, 115, 109, 1, 0, 0, 0, 1, 4, 1, 96, 0, 0, 3, 2, 1, 0, 5, 3, 1, 0, 1, 10, 14, 1, 12, 0, 65, 0, 65, 0, 65, 0, 252, 10, 0, 0, 11]),
    wasmSimd: probe([0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0, 10, 10, 1, 8, 0, 65, 0, 253, 15, 253, 98, 11]),
    offscreenCanvas: typeof OffscreenCanvas === 'function',
    webgpu: Boolean(navigator.gpu),
  };
  if (window.MsxAndroid) {
    try {
      env.android = JSON.parse(window.MsxAndroid.info());
    } catch (error) {
      env.android = String(error);
    }
  }
  if (navigator.gpu) {
    try {
      const adapter = await navigator.gpu.requestAdapter();
      if (adapter) {
        const info = adapter.info ?? (adapter.requestAdapterInfo ? await adapter.requestAdapterInfo() : {});
        env.gpuAdapter = { vendor: info.vendor, architecture: info.architecture, device: info.device, description: info.description, fallback: adapter.isFallbackAdapter };
        env.gpuFeatures = [...adapter.features].join(' ') || 'none';
        const l = adapter.limits;
        env.gpuLimits = { maxTextureDimension2D: l.maxTextureDimension2D, maxBufferSize: l.maxBufferSize, maxStorageBufferBindingSize: l.maxStorageBufferBindingSize, maxBindGroups: l.maxBindGroups };
        env.gpuCanvasFormat = navigator.gpu.getPreferredCanvasFormat();
      } else {
        env.gpuAdapter = 'requestAdapter returned null';
      }
    } catch (error) {
      env.gpuAdapter = `error: ${error}`;
    }
  }
  report.env = env;
  $('env').textContent = JSON.stringify(env, null, 2);
  return env;
}

function diff(a, b) {
  let sum = 0;
  let changed = 0;
  for (let i = 0; i < a.length; i += 4) {
    if (a[i + 3] === 0 && b[i + 3] === 0) continue;
    let worst = 0;
    for (let c = 0; c < 4; c++) {
      const d = Math.abs(a[i + c] - b[i + c]);
      sum += d;
      if (d > worst) worst = d;
    }
    if (worst > CHANGED) changed++;
  }
  return { mean: sum / a.length, changed: changed / (a.length / 4) };
}

function same(a, b) {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}

async function manifest() {
  const response = await fetch(new URL('index.json', EXAMPLES));
  if (!response.ok) throw new Error(`examples/index.json: ${response.status}`);
  const index = await response.json();
  const hidden = new Set(index.hidden ?? []);
  const list = index.examples.filter((e) => !hidden.has(e.file)).map((e) => ({ ...e, url: new URL(e.file, EXAMPLES) }));
  return list;
}

async function sceneOf(entry) {
  const response = await fetch(entry.url);
  if (!response.ok) throw new Error(`${entry.file}: ${response.status}`);
  const text = await response.text();
  return entry.file.endsWith('.svg') ? MsxScene.fromSvg(text) : MsxScene.fromSource(text);
}

function decodeSvg(svg) {
  return new Promise((resolve, reject) => {
    const url = URL.createObjectURL(new Blob([svg], { type: 'image/svg+xml' }));
    const img = new Image();
    img.onload = () => {
      URL.revokeObjectURL(url);
      resolve(img);
    };
    img.onerror = () => {
      URL.revokeObjectURL(url);
      reject(new Error('the browser could not decode the SVG output'));
    };
    img.src = url;
  });
}

let gpu = null;
let gpuReason = '';

async function openGpu() {
  if (gpu || gpuReason) return gpu;
  if (!MsxGpu.supported) {
    gpuReason = 'this browser has no WebGPU';
    return null;
  }
  try {
    gpu = await MsxGpu.create($('gpu'));
  } catch (error) {
    gpuReason = String(error);
  }
  return gpu;
}

function gpuPixels(scene, t) {
  const canvas = $('gpu');
  gpu.draw(scene, t);
  // Read in the same task as the draw, while the canvas still holds the frame.
  const copy = document.createElement('canvas');
  copy.width = canvas.width;
  copy.height = canvas.height;
  const ctx = copy.getContext('2d', { willReadFrequently: true });
  ctx.drawImage(canvas, 0, 0);
  return ctx.getImageData(0, 0, copy.width, copy.height).data;
}

async function testScene(entry) {
  const name = entry.file;
  const t0 = performance.now();
  let scene;
  try {
    scene = await sceneOf(entry);
  } catch (error) {
    add('fail', `${name}: parse`, String(error));
    return;
  }
  const parseMs = ms(t0);
  const notes = [`parse ${parseMs}`];
  let status = 'pass';
  const warn = (text) => {
    status = status === 'fail' ? status : 'warn';
    notes.push(text);
  };
  try {
    if (scene.warnings.length) warn(`${scene.warnings.length} import warnings`);
    const t1 = performance.now();
    const cpu = scene.rgba(0);
    notes.push(`cpu ${ms(t1)}`);

    const t2 = performance.now();
    const binary = scene.compile();
    const back = MsxScene.fromBinary(binary);
    const again = back.rgba(0);
    if (back.warnings.length) warn(`binary reader skipped ${back.warnings.length} records`);
    if (!same(cpu, again)) {
      status = 'fail';
      notes.push('the compiled scene renders differently from the source');
    } else {
      notes.push(`binary ${binary.length} B ok, ${ms(t2)}`);
    }
    back.free();

    const svg = scene.svg(0);
    if (!svg.trimStart().startsWith('<')) throw new Error('svg() did not return markup');
    await decodeSvg(svg);

    if (await openGpu()) {
      const shaders = scene.shaders.length > 0;
      try {
        await gpu.loadShaders(scene, entry.url);
        const t3 = performance.now();
        const pixels = gpuPixels(scene, 0);
        const d = diff(cpu, pixels);
        notes.push(`gpu ${ms(t3)}, mean diff ${d.mean.toFixed(2)}, changed ${(d.changed * 100).toFixed(1)}%`);
        if (shaders) notes.push('shader scene, the CPU draws the fallback color');
        else if (d.mean > GPU_FAIL) {
          status = 'fail';
          notes.push('GPU picture far from CPU');
        } else if (d.mean > GPU_WARN) warn('GPU picture differs from CPU');
      } catch (error) {
        warn(`gpu: ${error}`);
      }
    }
  } catch (error) {
    status = 'fail';
    notes.push(String(error));
  } finally {
    scene.free();
  }
  add(status, name, notes.join('; '));
}

async function testPlayback(list) {
  const animated = [];
  for (const entry of list) {
    const scene = await sceneOf(entry);
    if (scene.animated) animated.push(entry);
    scene.free();
    if (animated.length >= 2) break;
  }
  if (!animated.length) {
    add('skip', 'animation', 'no animated example');
    return;
  }
  const entry = animated[0];
  const scene = await sceneOf(entry);
  const a = scene.rgba(0);
  const b = scene.rgba(Math.max(scene.duration / 2, 0.1));
  add(same(a, b) ? 'fail' : 'pass', `animation: ${entry.file}`, `duration ${scene.duration}s, frame at t=0 and mid differ: ${!same(a, b)}`);
  scene.free();
}

async function testElement(list) {
  const entry = list.find((e) => e.file === 'basic_shapes.msx') ?? list[0];
  const holder = $('element');
  holder.replaceChildren();
  const view = document.createElement('msx-view');
  view.setAttribute('src', entry.url.href);
  const loaded = new Promise((resolve, reject) => {
    view.addEventListener('msx-load', () => resolve(), { once: true });
    view.addEventListener('msx-error', (e) => reject(e.detail ?? new Error('msx-error')), { once: true });
    setTimeout(() => reject(new Error('no msx-load event in 8 s')), 8000);
  });
  holder.appendChild(view);
  await loaded;
  const canvas = view.querySelector('canvas');
  if (!canvas) throw new Error('the element made no canvas');
  add('pass', '<msx-view>', `canvas ${canvas.width}x${canvas.height}`);
  if (MsxGpu.supported) {
    const g = document.createElement('msx-view');
    g.setAttribute('src', entry.url.href);
    g.setAttribute('renderer', 'gpu');
    const result = new Promise((resolve) => {
      g.addEventListener('msx-fallback', (e) => resolve(`fell back: ${e.detail}`), { once: true });
      g.addEventListener('msx-load', () => resolve('gpu'), { once: true });
      setTimeout(() => resolve('timeout'), 8000);
    });
    holder.appendChild(g);
    const how = await result;
    add(how === 'gpu' ? 'pass' : 'warn', '<msx-view renderer="gpu">', how);
  }
}

async function runAll() {
  $('run').disabled = true;
  $('results').replaceChildren();
  report.results = [];
  $('summary').textContent = 'Running...';
  const started = performance.now();
  await guard('environment', environment);
  await guard('wasm', async () => {
    const t = performance.now();
    await initMsx();
    add('pass', 'wasm module', `loaded and started in ${ms(t)}`);
  });
  await guard('gpu', async () => {
    const t = performance.now();
    await openGpu();
    if (gpu) add('pass', 'WebGPU', `renderer created in ${ms(t)}`);
    else add(MsxGpu.supported ? 'warn' : 'skip', 'WebGPU', gpuReason);
  });
  let list = [];
  await guard('examples', async () => {
    list = await manifest();
    add('pass', 'example list', `${list.length} scenes`);
  });
  for (const entry of list) await guard(entry.file, () => testScene(entry));
  await guard('animation', () => testPlayback(list));
  await guard('element', () => testElement(list));
  const count = (s) => report.results.filter((r) => r.status === s).length;
  const text = `${count('pass')} passed, ${count('warn')} warnings, ${count('fail')} failed, ${count('skip')} skipped in ${((performance.now() - started) / 1000).toFixed(1)} s`;
  report.summary = text;
  $('summary').textContent = text;
  $('summary').style.color = count('fail') ? '#ff6b6b' : count('warn') ? '#f2c55a' : '#6fd38a';
  $('run').disabled = false;
  $('copy').disabled = false;
  $('share').disabled = false;
}

function reportText() {
  const lines = ['MSX device lab', report.summary ?? '', '', JSON.stringify(report.env, null, 2), ''];
  for (const r of report.results) lines.push(`${r.status.toUpperCase().padEnd(4)} ${r.name}${r.note ? ` - ${r.note}` : ''}`);
  return lines.join('\n');
}

async function copyReport() {
  const text = reportText();
  try {
    if (window.MsxAndroid) window.MsxAndroid.copy(text);
    else await navigator.clipboard.writeText(text);
    $('summary').textContent = `${report.summary} (copied)`;
  } catch (error) {
    $('summary').textContent = `copy failed: ${error}`;
  }
}

async function shareReport() {
  const text = reportText();
  try {
    if (window.MsxAndroid) window.MsxAndroid.share(text);
    else if (navigator.share) await navigator.share({ title: 'MSX device lab', text });
    else await copyReport();
  } catch (error) {
    $('summary').textContent = `share failed: ${error}`;
  }
}

// ── Preview ──────────────────────────────────────────────────────────────

let previewScene = null;
let previewId = 0;
let raf = 0;

function frame(t) {
  if (!previewScene) return;
  previewScene.draw($('cpu'), t);
  const holder = $('svg');
  decodeSvg(previewScene.svg(t)).then((img) => holder.replaceChildren(img)).catch(() => {});
  if (gpu) {
    try {
      gpu.draw(previewScene, t);
    } catch (error) {
      $('previewlog').textContent = `gpu: ${error}`;
    }
  }
}

async function show(entry) {
  const id = ++previewId;
  cancelAnimationFrame(raf);
  $('previewlog').textContent = '';
  await initMsx();
  await openGpu();
  const scene = await sceneOf(entry);
  if (id !== previewId) {
    scene.free();
    return;
  }
  previewScene?.free();
  previewScene = scene;
  const note = [];
  if (scene.warnings.length) note.push(...scene.warnings);
  if (gpu) {
    try {
      await gpu.loadShaders(scene, entry.url);
    } catch (error) {
      note.push(`shaders: ${error}`);
    }
  } else if (gpuReason) note.push(`WebGPU: ${gpuReason}`);
  if (entry.note) note.push(entry.note);
  $('previewlog').textContent = note.join('\n');
  $('time').max = String(Math.max(scene.duration, 0.01));
  $('time').value = '0';
  $('play').checked = false;
  frame(0);
}

function loop(now) {
  if (!$('play').checked || !previewScene) return;
  const length = Math.max(previewScene.duration, 0.01);
  const t = (now / 1000) % length;
  $('time').value = String(t);
  frame(t);
  raf = requestAnimationFrame(loop);
}

$('run').addEventListener('click', runAll);
$('copy').addEventListener('click', copyReport);
$('share').addEventListener('click', shareReport);
$('time').addEventListener('input', () => frame(Number($('time').value)));
$('play').addEventListener('change', () => {
  cancelAnimationFrame(raf);
  if ($('play').checked) raf = requestAnimationFrame(loop);
});
$('aa').addEventListener('change', () => {
  if (gpu) {
    gpu.antialias = $('aa').checked;
    frame(Number($('time').value));
  }
});

(async function start() {
  fetch(new URL('../build.json', import.meta.url))
    .then((r) => (r.ok ? r.json() : null))
    .then((b) => {
      if (b) $('build').textContent = `build ${b.commit} ${b.date}`;
    })
    .catch(() => {});
  await guard('environment', environment);
  try {
    const list = await manifest();
    const pick = $('pick');
    for (const entry of list) {
      const option = document.createElement('option');
      option.value = entry.file;
      option.textContent = entry.title ? `${entry.title} (${entry.file})` : entry.file;
      pick.appendChild(option);
    }
    pick.addEventListener('change', () => show(list.find((e) => e.file === pick.value)).catch((e) => ($('previewlog').textContent = String(e))));
    if (list.length) show(list[0]).catch((e) => ($('previewlog').textContent = String(e)));
  } catch (error) {
    $('previewlog').textContent = String(error);
  }
})();
