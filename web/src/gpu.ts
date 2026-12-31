// The waveform's shapes on the GPU: WebGPU where the browser has it, else WebGL2. Every shape is one instance of 8
// floats [x0, y0, x1, y1, color, alpha, kind, width] (crates/wireskein-view-wasm paint.rs: kind 0 a rectangle, 1 a
// segment `width` px thick) in CSS px; a color below 0 is an entry of the theme's palette (a uniform: dark / light is
// a uniform change), else 0xRRGGBB (a channel's own colour).

// the order of paint.rs's `pal` entries
export const PALETTE_KEYS = [
  'bg', 'laneAlt', 'grid', 'text', 'dim', 'analog', 'accent', 'cursorA', 'cursorB', 'marker',
  'ok', 'note', 'warn', 'error', 'unread', 'sel', 'pass', 'fail', 'likely', 'doubt', 'unchecked', 'refMarker',
  'side', 'sideDim', 'sideAccent',
] as const;
export type PalKey = (typeof PALETTE_KEYS)[number];
export type Pal = Record<PalKey, string>;
const N_PAL = 28;

// the desktop app's colours (crates/wireskein-gui theme.rs)
export const DARK: Pal = {
  bg: '#15171c', laneAlt: '#1a1d23', grid: '#2a2e36', text: '#dde1e8', dim: '#8a93a3', analog: '#6cb4ff',
  accent: '#ffd14a', cursorA: '#ff6bd6', cursorB: '#5fe3ff', marker: '#f2a63b', ok: '#2f5d8c', note: '#8a6d1f',
  warn: '#a0561a', error: '#b0303a', unread: '#5a5a66', sel: '#ffffff', pass: '#3fb950', fail: '#f04a4a',
  likely: '#e3b341', doubt: '#f07a3a', unchecked: '#e39a2a', refMarker: '#a48cf5', side: '#1b1e24', sideDim: '#8a93a3', sideAccent: '#ffd14a',
};
export const LIGHT: Pal = {
  bg: '#fbfbfc', laneAlt: '#f1f3f6', grid: '#dce0e6', text: '#1d222b', dim: '#6a7280', analog: '#1d6fd6',
  accent: '#c27a00', cursorA: '#d02fa8', cursorB: '#008eb0', marker: '#c86a00', ok: '#c9dcf2', note: '#f3e1a6',
  warn: '#f6c699', error: '#f2aeb3', unread: '#c8c8d0', sel: '#101010', pass: '#1e8e3e', fail: '#d02424',
  likely: '#e3b341', doubt: '#f07a3a', unchecked: '#e39a2a', refMarker: '#6a4fd0', side: '#e9ebef', sideDim: '#4b525e', sideAccent: '#7d4e00',
};

function hex(c: string): [number, number, number] {
  const n = parseInt(c.slice(1), 16);
  return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
}

const palCache = new Map<Pal, Float32Array>();
/** The palette as the shaders' uniform (made once a palette). */
export function paletteFloats(p: Pal): Float32Array {
  let f = palCache.get(p);
  if (!f) palCache.set(p, (f = makePaletteFloats(p)));
  return f;
}
function makePaletteFloats(p: Pal): Float32Array {
  const out = new Float32Array(N_PAL * 4);
  PALETTE_KEYS.forEach((k, i) => {
    const [r, g, b] = hex(p[k]);
    out.set([r, g, b, 1], i * 4);
  });
  return out;
}

/** A colour code as CSS (the texts on the 2D canvas). */
export function cssColor(code: number, p: Pal): string {
  if (code < 0) return p[PALETTE_KEYS[-code - 1]] ?? '#f0f';
  return '#' + Math.round(code).toString(16).padStart(6, '0');
}

export interface Renderer {
  readonly kind: 'WebGPU' | 'WebGL2';
  /** `n` instances of `inst` drawn over a canvas `w` x `h` CSS px (its own size set by the caller). */
  draw(inst: Float32Array, n: number, w: number, h: number, pal: Float32Array): void;
  dispose(): void;
  /** Once what it draws with is gone (the driver started again, too many pages' contexts): another is to be made. */
  lost: Promise<void>;
}

const WGSL = /* wgsl */ `
struct U { size: vec2f, pad: vec2f, pal: array<vec4f, ${N_PAL}> };
@group(0) @binding(0) var<uniform> u: U;
struct O { @builtin(position) p: vec4f, @location(0) c: vec4f };
@vertex fn vs(@builtin(vertex_index) vi: u32, @location(0) a: vec4f, @location(1) b: vec4f) -> O {
  var corners = array<vec2f, 6>(vec2f(0., 0.), vec2f(1., 0.), vec2f(0., 1.), vec2f(0., 1.), vec2f(1., 0.), vec2f(1., 1.));
  let k = corners[vi];
  var pos: vec2f;
  if (b.z < 0.5) {
    pos = mix(a.xy, a.zw, k);
  } else {
    let d = a.zw - a.xy;
    let len = max(length(d), 1e-3);
    let nrm = vec2f(-d.y, d.x) / len * (b.w * 0.5);
    pos = mix(a.xy, a.zw, k.x) + nrm * (k.y * 2. - 1.);
  }
  let ndc = vec2f(pos.x / u.size.x * 2. - 1., 1. - pos.y / u.size.y * 2.);
  var c: vec4f;
  if (b.x < 0.) {
    c = u.pal[u32(-b.x - 1.)];
  } else {
    let n = u32(b.x);
    c = vec4f(f32((n >> 16u) & 255u), f32((n >> 8u) & 255u), f32(n & 255u), 255.) / 255.;
  }
  let al = c.a * b.y;
  var o: O;
  o.p = vec4f(ndc, 0., 1.);
  o.c = vec4f(c.rgb * al, al);
  return o;
}
@fragment fn fs(o: O) -> @location(0) vec4f { return o.c; }
`;

let devicePromise: Promise<{ device: GPUDevice; info: string } | null> | null = null;

/** One GPU device for every canvas (null: no WebGPU here). */
export function gpuDevice() {
  if (!devicePromise) {
    devicePromise = (async () => {
      if (!('gpu' in navigator)) return null;
      try {
        const adapter = await navigator.gpu.requestAdapter({ powerPreference: 'high-performance' });
        if (!adapter) return null;
        const device = await adapter.requestDevice();
        // (lost: the next one asked for is a new one)
        void device.lost.then(() => (devicePromise = null));
        const i = adapter.info;
        const info = [i?.vendor, i?.architecture, i?.description].filter((x) => x).join(' ') || 'adapter';
        return { device, info };
      } catch (e) {
        console.warn('WebGPU:', e);
        return null;
      }
    })();
  }
  return devicePromise;
}

export let gpuInfo = '';
/** What the waveforms are drawn with (empty: none drawn yet). */
export let gpuUsed = '';

class GpuRenderer implements Renderer {
  readonly kind = 'WebGPU' as const;
  readonly lost: Promise<void>;
  private ctx: GPUCanvasContext;
  private pipeline: GPURenderPipeline;
  private ubuf: GPUBuffer;
  private bind: GPUBindGroup;
  private ibuf: GPUBuffer | null = null;
  private cap = 0;
  // the uniform's values, written to the GPU only when the size or the palette changes
  private u = new Float32Array(4 + N_PAL * 4);
  private uPal: Float32Array | null = null;
  constructor(
    private device: GPUDevice,
    canvas: HTMLCanvasElement,
  ) {
    this.ctx = canvas.getContext('webgpu') as GPUCanvasContext;
    this.lost = device.lost.then(() => {});
    const format = navigator.gpu.getPreferredCanvasFormat();
    this.ctx.configure({ device, format, alphaMode: 'opaque' });
    const module = device.createShaderModule({ code: WGSL });
    this.pipeline = device.createRenderPipeline({
      layout: 'auto',
      vertex: {
        module,
        entryPoint: 'vs',
        buffers: [
          {
            arrayStride: 32,
            stepMode: 'instance',
            attributes: [
              { shaderLocation: 0, offset: 0, format: 'float32x4' },
              { shaderLocation: 1, offset: 16, format: 'float32x4' },
            ],
          },
        ],
      },
      fragment: {
        module,
        entryPoint: 'fs',
        targets: [
          {
            format,
            blend: {
              color: { srcFactor: 'one', dstFactor: 'one-minus-src-alpha', operation: 'add' },
              alpha: { srcFactor: 'one', dstFactor: 'one-minus-src-alpha', operation: 'add' },
            },
          },
        ],
      },
      primitive: { topology: 'triangle-list' },
    });
    this.ubuf = device.createBuffer({ size: 16 + N_PAL * 16, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
    this.bind = device.createBindGroup({
      layout: this.pipeline.getBindGroupLayout(0),
      entries: [{ binding: 0, resource: { buffer: this.ubuf } }],
    });
  }
  draw(inst: Float32Array, n: number, w: number, h: number, pal: Float32Array) {
    const d = this.device;
    const bytes = n * 32;
    if (bytes > this.cap) {
      this.ibuf?.destroy();
      this.cap = Math.max(bytes, this.cap * 2, 1 << 16);
      this.ibuf = d.createBuffer({ size: this.cap, usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST });
    }
    if (n > 0) d.queue.writeBuffer(this.ibuf!, 0, inst.buffer, inst.byteOffset, bytes);
    const u = this.u;
    if (u[0] !== w || u[1] !== h || this.uPal !== pal) {
      u[0] = w;
      u[1] = h;
      u.set(pal, 4);
      this.uPal = pal;
      d.queue.writeBuffer(this.ubuf, 0, u);
    }
    const enc = d.createCommandEncoder();
    const pass = enc.beginRenderPass({
      colorAttachments: [
        {
          view: this.ctx.getCurrentTexture().createView(),
          clearValue: { r: pal[0], g: pal[1], b: pal[2], a: 1 },
          loadOp: 'clear',
          storeOp: 'store',
        },
      ],
    });
    if (n > 0) {
      pass.setPipeline(this.pipeline);
      pass.setBindGroup(0, this.bind);
      pass.setVertexBuffer(0, this.ibuf!);
      pass.draw(6, n);
    }
    pass.end();
    d.queue.submit([enc.finish()]);
  }
  dispose() {
    this.ibuf?.destroy();
    this.ubuf.destroy();
    this.ctx.unconfigure();
  }
}

const VS = `#version 300 es
in vec4 a; in vec4 b;
uniform vec2 size; uniform vec4 pal[${N_PAL}];
out vec4 c;
void main() {
  vec2 corners[6] = vec2[6](vec2(0., 0.), vec2(1., 0.), vec2(0., 1.), vec2(0., 1.), vec2(1., 0.), vec2(1., 1.));
  vec2 k = corners[gl_VertexID];
  vec2 pos;
  if (b.z < 0.5) { pos = mix(a.xy, a.zw, k); }
  else {
    vec2 d = a.zw - a.xy; float len = max(length(d), 1e-3);
    vec2 n = vec2(-d.y, d.x) / len * (b.w * 0.5);
    pos = mix(a.xy, a.zw, k.x) + n * (k.y * 2. - 1.);
  }
  gl_Position = vec4(pos.x / size.x * 2. - 1., 1. - pos.y / size.y * 2., 0., 1.);
  vec4 p;
  if (b.x < 0.) { p = pal[int(-b.x - 1.)]; }
  else {
    uint n = uint(b.x);
    p = vec4(float((n >> 16u) & 255u), float((n >> 8u) & 255u), float(n & 255u), 255.) / 255.;
  }
  float al = p.a * b.y;
  c = vec4(p.rgb * al, al);
}`;
const FS = `#version 300 es
precision mediump float; in vec4 c; out vec4 o; void main() { o = c; }`;

class GlRenderer implements Renderer {
  readonly kind = 'WebGL2' as const;
  readonly lost: Promise<void>;
  private gl: WebGL2RenderingContext;
  private prog: WebGLProgram;
  private vao: WebGLVertexArrayObject;
  private buf: WebGLBuffer;
  private uSize: WebGLUniformLocation;
  private uPal: WebGLUniformLocation;
  constructor(canvas: HTMLCanvasElement) {
    const gl = canvas.getContext('webgl2', { antialias: false, premultipliedAlpha: true, alpha: false, preserveDrawingBuffer: true });
    if (!gl) throw new Error('WebGL2 is not available');
    this.gl = gl;
    this.lost = new Promise((done) => {
      // (kept from being lost for good: drawn with again once the browser gives it back)
      canvas.addEventListener('webglcontextlost', (e) => e.preventDefault(), { once: true });
      canvas.addEventListener('webglcontextrestored', () => done(), { once: true });
    });
    const sh = (t: number, src: string) => {
      const s = gl.createShader(t)!;
      gl.shaderSource(s, src);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) ?? 'shader');
      return s;
    };
    const p = gl.createProgram()!;
    gl.attachShader(p, sh(gl.VERTEX_SHADER, VS));
    gl.attachShader(p, sh(gl.FRAGMENT_SHADER, FS));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p) ?? 'link');
    this.prog = p;
    this.vao = gl.createVertexArray()!;
    this.buf = gl.createBuffer()!;
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buf);
    const la = gl.getAttribLocation(p, 'a');
    const lb = gl.getAttribLocation(p, 'b');
    gl.enableVertexAttribArray(la);
    gl.vertexAttribPointer(la, 4, gl.FLOAT, false, 32, 0);
    gl.vertexAttribDivisor(la, 1);
    gl.enableVertexAttribArray(lb);
    gl.vertexAttribPointer(lb, 4, gl.FLOAT, false, 32, 16);
    gl.vertexAttribDivisor(lb, 1);
    gl.bindVertexArray(null);
    this.uSize = gl.getUniformLocation(p, 'size')!;
    this.uPal = gl.getUniformLocation(p, 'pal')!;
  }
  draw(inst: Float32Array, n: number, w: number, h: number, pal: Float32Array) {
    const gl = this.gl;
    gl.viewport(0, 0, gl.drawingBufferWidth, gl.drawingBufferHeight);
    gl.clearColor(pal[0], pal[1], pal[2], 1);
    gl.clear(gl.COLOR_BUFFER_BIT);
    if (n === 0) return;
    gl.useProgram(this.prog);
    gl.uniform2f(this.uSize, w, h);
    gl.uniform4fv(this.uPal, pal);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buf);
    gl.bufferData(gl.ARRAY_BUFFER, inst.subarray(0, n * 8), gl.STREAM_DRAW);
    gl.drawArraysInstanced(gl.TRIANGLES, 0, 6, n);
    gl.bindVertexArray(null);
  }
  dispose() {
    this.gl.getExtension('WEBGL_lose_context')?.loseContext();
  }
}

/** `?gpu=webgl2` forces WebGL2; else WebGPU when the browser gives a device. */
export async function makeRenderer(canvas: HTMLCanvasElement): Promise<Renderer> {
  const want = new URLSearchParams(location.search).get('gpu');
  if (want !== 'webgl2') {
    const g = await gpuDevice();
    if (g) {
      gpuInfo = g.info;
      gpuUsed = ['WebGPU', g.info].filter(Boolean).join(' · ');
      return new GpuRenderer(g.device, canvas);
    }
  }
  gpuUsed = 'WebGL2';
  return new GlRenderer(canvas);
}
