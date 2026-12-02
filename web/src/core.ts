// The screen's side of the core worker: commands and requests sent to it, its state and strings as signals, and the
// frame loop (once per animation frame while something moves: every wave panel and list in view asked for at once,
// their answers drawn when they come; one request out at a time).

import { createSignal } from 'solid-js';
import type { Cmd, FrameReply, FrameRequest, Outcome, PointerEv, ToCore } from './protocol';

const worker = new Worker(new URL('./core.worker.ts', import.meta.url), { type: 'module' });
let nextId = 1;
const pending = new Map<number, (v: unknown) => void>();

export const [ready, setReady] = createSignal(false);
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export type State = any;
export const [st, setSt] = createSignal<State>(null);
export const [texts, setTexts] = createSignal<Record<string, string>>({});
export const [dark, setDark] = createSignal(new URLSearchParams(location.search).get('light') !== '1');
export const [busy, setBusy] = createSignal(false);
export const [lastError, setLastError] = createSignal<string | null>(null);

/** A string of the core's catalogue in the session's language (its key when it has none). */
export const t = (key: string) => texts()[key] ?? key;

function send(m: ToCore, transfer: Transferable[] = []) {
  worker.postMessage(m, transfer);
}

function request<T>(m: ToCore, transfer: Transferable[] = []): Promise<T> {
  const id = nextId++;
  return new Promise<T>((res) => {
    pending.set(id, res as (v: unknown) => void);
    send({ ...m, id } as ToCore, transfer);
  });
}

/** Outcomes the app acts on (an export to save, a frontend action). */
let onOutcome: (o: Outcome) => void = () => {};
export function setOutcomeHandler(f: (o: Outcome) => void) {
  onOutcome = f;
}
function took(o: Outcome) {
  if (!o.ok && o.error) setLastError(o.error);
  else if (o.ok) setLastError(null);
  onOutcome(o);
  requestDraw();
  return o;
}

export const cmd = (c: Cmd) => request<Outcome>({ t: 'cmd', cmd: c }).then(took);
export const runId = (id: string) => request<Outcome>({ t: 'run', cmd: id }).then(took);
export const key = (ctrl: boolean, shift: boolean, alt: boolean, k: string) =>
  request<Outcome>({ t: 'key', ctrl, shift, alt, key: k }).then((o) => (o.bound ? took(o) : o));
/** A recording's bytes opened; `origin`: the URL they were fetched from (a save goes back there when served by
 * `wireskein gui`). */
export const openBytes = (name: string, bytes: ArrayBuffer, part = 0, origin?: string) =>
  request<Outcome>({ t: 'open', name, bytes, part, origin }, [bytes]).then(took);
/** Capture `capture` of the run open, from its bytes (`part`: its number in the file, -1 the first). */
export const openRunCaptureBytes = (capture: number, name: string, bytes: ArrayBuffer, part: number, origin: string) =>
  request<Outcome>({ t: 'runCapture', capture, name, bytes, part, origin }, [bytes]).then(took);

/** What the server that serves the app answers (`wireskein gui`'s /api/info): it writes a recording back and gives
 * runs; null: a static host (saves are downloads, no runs). */
export interface Served {
  wireskein: string;
  api: number;
  save: boolean;
  runs: boolean;
  /** a run's report made in the background, its progress polled (API 4) */
  run_progress?: boolean;
}
export const [served, setServed] = createSignal<Served | null>(null);
export async function probeServer() {
  try {
    // the page's own answer says whether it came from `wireskein gui` (a static host has no /api/ to ask)
    const head = await fetch(location.pathname, { method: 'HEAD', credentials: 'same-origin' });
    if (!head.headers.get('x-wireskein-gui')) {
      setServed(null);
      return null;
    }
    const r = await fetch('/api/info', { credentials: 'same-origin' });
    const j = r.ok && (r.headers.get('content-type') ?? '').startsWith('application/json') ? await r.json() : null;
    setServed(j && typeof j.api === 'number' ? (j as Served) : null);
  } catch {
    setServed(null);
  }
  return served();
}
/** A message that is not an error (a file saved). */
export const [notice, setNotice] = createSignal<string | null>(null);
/** A recording opened as the reference beside the one open (compared, aligned in time). */
export const openReference = (name: string, bytes: ArrayBuffer) =>
  request<Outcome>({ t: 'reference', name, bytes }, [bytes]).then(took);
export const pointer = (view: number, ev: PointerEv) => {
  requestDraw();
  return request<Outcome>({ t: 'ptr', view, ev });
};
export const palette = (q: string) => request<{ id: string; label: string; keys: string[] }[]>({ t: 'palette', q });
export const keysList = () => request<{ id: string; label: string; keys: string[] }[]>({ t: 'keys' });
export const protocols = () => request<Protocol[]>({ t: 'protocols' });
export const rangeBytes = (capId: string) =>
  request<{ ok: boolean; name?: string; bytes?: ArrayBuffer; error?: string }>({ t: 'range', capId });
export const stateNow = () => request<State>({ t: 'state' });

export interface Protocol {
  name: string;
  role_sets: { name: string; many: boolean; optional: boolean }[][];
  settings: { key: string; label: string; kind: { int?: [number, number]; float?: [number, number]; choice?: unknown[] } }[];
}

// ------------------------------------------------------------------------------------------------ the frame loop

export interface WaveSink {
  id: number;
  size(): { w: number; h: number } | null;
  draw(inst: Float32Array, json: string): void;
}
export interface ListSink {
  id: number;
  want(): { first: number; count: number } | null;
  rows(json: string): void;
}
const waves = new Set<WaveSink>();
const lists = new Set<ListSink>();
export function addWave(w: WaveSink) {
  waves.add(w);
  requestDraw();
  return () => waves.delete(w);
}
export function addList(l: ListSink) {
  lists.add(l);
  requestDraw();
  return () => lists.delete(l);
}

let dirty = true;
let inFlight = false;
let lastSent = 0;
let lastFrame = new Map<number, number>();
let charPx = 6.6;
/** what the next frame request carries for the bench */
export const benchQueue: { zoom: number; frame: number; sweep: boolean }[] = [];
/** each frame: when it went, when it came, the worker's and the wasm's time (the speed panel, the bench) */
export const perf = {
  frames: 0,
  last: { worker: 0, wasm: 0, roundTrip: 0, draw: 0, shapes: 0 },
  mem: { wasm: 0, summaries: 0 },
  timings: {} as Record<string, number | null>,
  firstPaint: null as number | null,
};
const frameHooks = new Set<(r: FrameReply, roundTrip: number) => void>();
export function onFrame(f: (r: FrameReply, roundTrip: number) => void) {
  frameHooks.add(f);
  return () => frameHooks.delete(f);
}
let continuous = false;
export function setContinuous(on: boolean) {
  continuous = on;
  requestDraw();
}
export function requestDraw() {
  dirty = true;
}
let moving = false;

function measureChar() {
  const c = document.createElement('canvas').getContext('2d')!;
  c.font = '11px ui-monospace, SFMono-Regular, Menlo, Consolas, monospace';
  charPx = c.measureText('0').width || 6.6;
}

function tick() {
  requestAnimationFrame(tick);
  if (!ready() || inFlight) return;
  if (!(dirty || busy() || moving || continuous)) return;
  const now = performance.now();
  const views: FrameRequest['views'] = [];
  for (const w of waves) {
    const s = w.size();
    if (!s || s.w < 20 || s.h < 20) continue;
    const prev = lastFrame.get(w.id) ?? now;
    views.push({ id: w.id, w: s.w, h: s.h, dt: (now - prev) / 1e3 });
    lastFrame.set(w.id, now);
  }
  const ls: FrameRequest['lists'] = [];
  for (const l of lists) {
    const want = l.want();
    if (want) ls.push({ id: l.id, ...want });
  }
  dirty = false;
  inFlight = true;
  lastSent = now;
  const req: FrameRequest = { seq: perf.frames, charPx, views, lists: ls, bench: benchQueue.splice(0) };
  send({ t: 'frame', req });
}

function onFrameReply(r: FrameReply) {
  inFlight = false;
  const roundTrip = performance.now() - lastSent;
  perf.frames++;
  const t0 = performance.now();
  let anyMoving = false;
  for (const v of r.views) {
    for (const w of waves)
      if (w.id === v.id) {
        w.draw(v.inst, v.json);
        if (v.json.includes('"moving":true')) anyMoving = true;
      }
  }
  // the state first: the lists' rows are laid out by the columns it gives
  if (r.state) {
    const s = JSON.parse(r.state);
    const langChanged = st()?.lang !== s.lang;
    setSt(s);
    if (langChanged) loadTexts();
  }
  for (const l of r.lists) for (const s of lists) if (s.id === l.id) s.rows(l.json);
  moving = anyMoving;
  setBusy(r.busy);
  perf.last = { worker: r.ms.worker, wasm: r.ms.wasm, roundTrip, draw: performance.now() - t0, shapes: perf.last.shapes };
  perf.mem = r.mem;
  perf.timings = r.timings;
  for (const f of frameHooks) f(r, roundTrip);
}

async function loadTexts() {
  setTexts(await request<Record<string, string>>({ t: 'texts' }));
  document.documentElement.lang = st()?.lang === 'Ja' ? 'ja' : 'en';
}

worker.onmessage = (e: MessageEvent) => {
  const m = e.data as { t: string; id?: number; v?: unknown };
  if (m.t === 'ready') {
    setReady(true);
    loadTexts();
    return;
  }
  if (m.t === 'frame') return onFrameReply(e.data as FrameReply);
  if (m.t === 'res' && m.id !== undefined) {
    const f = pending.get(m.id);
    pending.delete(m.id);
    f?.(m.v);
  }
};
worker.onerror = (e) => console.error('core worker:', e.message);

measureChar();
requestAnimationFrame(tick);
