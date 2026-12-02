// The core worker: the session (crates/wireskein-view through wasm-bindgen) lives here, so the screen's thread never
// waits on it. It applies the commands and pointer events the screen sends, steps the summary jobs a few ms at a
// time between messages, hands analyze and decode to a worker of their own (engine.worker.ts: the frames go on
// while they run; the compared recording's analysis to another, on its bytes) and answers each frame request with
// the wave panels' shapes, the lists' rows and the state.

import init, { WebCore } from './wasm-pkg/wireskein_view_wasm.js';
import type { FrameReply, FrameRequest, ToCore } from './protocol';

const post = (m: unknown, t: Transferable[] = []) => (self as unknown as Worker).postMessage(m, t);
let core: WebCore;
let memory: WebAssembly.Memory | null = null;
const queue: ToCore[] = [];
let readyDone = false;

// the engine: analyze and decode apart
let engine: Worker | null = null;
let engineBytes: { name: string; bytes: ArrayBuffer } | null = null;
// the bytes of the last file sent to open (the engine takes them once the core has opened them: at once, or once
// the question about the recording open is answered)
let pendingOpen: { name: string; bytes: ArrayBuffer } | null = null;
let lastGen = -1;
const out = new Map<number, number>(); // job id -> when sent (the main recording's jobs)

// the compared recording's analysis: an engine of its own, opened on its bytes (the reference's generation it holds)
let refEngine: Worker | null = null;
let refGen = -1;
const refOut = new Set<number>();

function newEngine() {
  engine?.terminate();
  engine = new Worker(new URL('./engine.worker.ts', import.meta.url), { type: 'module' });
  engine.onmessage = (e: MessageEvent) => {
    const m = e.data as { id: number; result: string; ms: number; mem: number };
    if (!out.has(m.id)) return;
    out.delete(m.id);
    timings.engineMem = m.mem;
    const t0 = performance.now();
    core.finish_remote(m.id, m.result);
    timings.analysisTakeMs = performance.now() - t0;
    timings.analysisMs = m.ms;
    schedule();
  };
  if (engineBytes) engine.postMessage({ t: 'bytes', name: engineBytes.name, bytes: engineBytes.bytes.slice(0) });
}

/** The reference's engine for its recording of generation `gen` (a new one when the reference changed). */
function refEngineFor(gen: number): Worker {
  if (refEngine && refGen === gen) return refEngine;
  refEngine?.terminate();
  refOut.clear();
  refGen = gen;
  const w = new Worker(new URL('./engine.worker.ts', import.meta.url), { type: 'module' });
  w.onmessage = (e: MessageEvent) => {
    const m = e.data as { id: number; result: string };
    if (!refOut.has(m.id)) return;
    refOut.delete(m.id);
    core.finish_remote(m.id, m.result);
    schedule();
  };
  const bytes = core.reference_bytes();
  w.postMessage({ t: 'bytes', name: core.reference_name(), bytes: bytes.buffer }, [bytes.buffer]);
  refEngine = w;
  return w;
}

const timings: Record<string, number | null> = {
  openMs: null,
  analysisMs: null,
  analysisTakeMs: null,
  engineMem: null,
  longestStepMs: null,
  steps: null,
  stepsOver16Ms: null,
};

// the jobs between messages: a slice of a few ms, then the event loop (frame requests come in between)
const chan = new MessageChannel();
let scheduled = false;
function schedule() {
  if (!scheduled) {
    scheduled = true;
    chan.port2.postMessage(0);
  }
}
chan.port1.onmessage = () => {
  scheduled = false;
  pump();
};

function pump() {
  if (!readyDone) return;
  for (;;) {
    const r = core.take_remote();
    if (!r) break;
    const j = JSON.parse(r) as { id: number; part: number; request: unknown; ref: number | null };
    const run = { t: 'run', id: j.id, part: j.part, request: JSON.stringify(j.request) };
    if (j.ref !== null && j.ref !== undefined) {
      // the compared recording's: on its own bytes
      const w = refEngineFor(j.ref);
      refOut.add(j.id);
      w.postMessage(run);
      continue;
    }
    if (!engine) newEngine();
    out.set(j.id, performance.now());
    engine!.postMessage(run);
  }
  const t0 = performance.now();
  let more = false;
  while (performance.now() - t0 < 6) {
    const a = performance.now();
    more = core.step(1);
    // a step holds the worker (and the frames asked for meanwhile): the longest since the recording opened, and
    // how many held it longer than a frame at 60 Hz
    const ms = performance.now() - a;
    timings.longestStepMs = Math.max(timings.longestStepMs ?? 0, ms);
    timings.steps = (timings.steps ?? 0) + 1;
    timings.stepsOver16Ms = (timings.stepsOver16Ms ?? 0) + (ms > 16 ? 1 : 0);
    if (!more) break;
  }
  if (more) schedule();
}

function cancelled() {
  const ids = Array.from(core.take_cancelled_remote());
  // the engine that ran a cancelled job is made again (its work let go); the other one's go on
  if (ids.some((id) => out.has(id))) {
    out.clear();
    newEngine();
  }
  // (and once the reference is closed, its engine with its bytes let go)
  if (ids.some((id) => refOut.has(id)) || (refEngine && !core.reference_name())) {
    refEngine?.terminate();
    refEngine = null;
    refGen = -1;
    refOut.clear();
  }
}

let lastState = '';
function frame(req: FrameRequest) {
  const t0 = performance.now();
  for (const b of req.bench ?? []) core.bench_view(b.zoom, b.frame, b.sweep);
  const views: FrameReply['views'] = [];
  const tr: Transferable[] = [];
  let wasmMs = 0;
  for (const v of req.views) {
    const a = performance.now();
    const inst = core.frame(v.id, v.w, v.h, req.charPx, v.dt);
    const json = core.frame_json();
    wasmMs += performance.now() - a;
    views.push({ id: v.id, inst, json });
    tr.push(inst.buffer);
  }
  const lists = req.lists.map((l) => ({ id: l.id, json: core.list(l.id, l.first, l.count) }));
  const st = core.state();
  const state = st !== lastState ? st : null;
  lastState = st;
  const reply: FrameReply = {
    t: 'frame',
    seq: req.seq,
    views,
    lists,
    state,
    busy: core.busy() || out.size > 0 || refOut.size > 0,
    ms: { worker: performance.now() - t0, wasm: wasmMs },
    mem: { wasm: memory?.buffer.byteLength ?? 0, summaries: core.summary_bytes() },
    timings,
  };
  post(reply, tr);
}

function handle(m: ToCore) {
  const reply = (v: unknown, t: Transferable[] = []) => {
    if (m.id !== undefined) post({ t: 'res', id: m.id, v }, t);
  };
  // an outcome with a file to keep (a recording with its markers written in): its bytes go with it
  const replyOutcome = (json: string) => {
    const r = JSON.parse(json);
    if (r.file) {
      const b = core.take_file();
      r.file.bytes = b.buffer;
      reply(r, [b.buffer]);
    } else reply(r);
  };
  switch (m.t) {
    case 'cmd':
      replyOutcome(core.apply(JSON.stringify(m.cmd)));
      break;
    case 'run':
      replyOutcome(core.run_id(m.cmd));
      break;
    case 'key':
      replyOutcome(core.key(m.ctrl, m.shift, m.alt, m.key));
      break;
    case 'open': {
      const t0 = performance.now();
      pendingOpen = { name: m.name, bytes: m.bytes };
      // fetched from a URL: the core keeps it, and a save gives the file back to be written there
      const r = m.origin
        ? core.open_bytes_from(m.name, new Uint8Array(m.bytes), m.part ?? 0, m.origin)
        : core.open_bytes(m.name, new Uint8Array(m.bytes), m.part ?? 0);
      timings.openMs = performance.now() - t0;
      replyOutcome(r);
      break;
    }
    case 'runCapture': {
      // a capture of the run open (the core names it as run.json does; `part`: its number in the file, -1 the first)
      const t0 = performance.now();
      pendingOpen = { name: m.name, bytes: m.bytes };
      const r = core.open_run_capture_bytes(m.capture, new Uint8Array(m.bytes), m.part, m.origin);
      timings.openMs = performance.now() - t0;
      replyOutcome(r);
      break;
    }
    case 'reference':
      // a second recording beside the one open, aligned in time (its summaries are the core's jobs)
      replyOutcome(core.open_reference_bytes(m.name, new Uint8Array(m.bytes)));
      break;
    case 'ptr':
      reply(JSON.parse(core.pointer(m.view, JSON.stringify(m.ev))));
      break;
    case 'frame':
      frame(m.req);
      break;
    case 'palette':
      reply(JSON.parse(core.palette(m.q)));
      break;
    case 'keys':
      reply(JSON.parse(core.keys()));
      break;
    case 'texts':
      reply(JSON.parse(core.texts()));
      break;
    case 'protocols':
      reply(JSON.parse(core.protocols()));
      break;
    case 'range': {
      try {
        const bytes = core.range_bytes(m.capId);
        reply({ ok: true, name: core.range_name(), bytes: bytes.buffer }, [bytes.buffer]);
      } catch (e) {
        reply({ ok: false, error: String((e as Error).message ?? e) });
      }
      break;
    }
    case 'state':
      reply(JSON.parse(core.state()));
      break;
  }
  opened();
  cancelled();
  schedule();
}

/** Another recording open since the last message (at once, or once a question was answered): its timings anew,
 * and the engine given its bytes when they are new to it. */
function opened() {
  const g = core.generation();
  const same = g === lastGen;
  if (!same) {
    lastGen = g;
    timings.longestStepMs = null;
    timings.steps = null;
    timings.stepsOver16Ms = null;
    timings.analysisMs = null;
    timings.analysisTakeMs = null;
  }
  switch (core.engine_change()) {
    case 1: {
      const name = core.engine_name();
      const mine = pendingOpen && pendingOpen.name === name ? pendingOpen : null;
      const bytes = mine ? mine.bytes : (core.engine_bytes(true).buffer as ArrayBuffer);
      if (mine) core.engine_bytes(false);
      const kept = same && engine && engineBytes?.name === name;
      engineBytes = { name, bytes };
      pendingOpen = null;
      if (kept) {
        // the same recording, its markers or notes written into its bytes: its lines as they were, so the engine
        // takes the new bytes and the jobs it runs go on
        engine!.postMessage({ t: 'bytes', name, bytes: bytes.slice(0) });
        break;
      }
      out.clear();
      newEngine();
      break;
    }
    case 2:
      engineBytes = null;
      out.clear();
      break;
  }
  if (!core.asking()) pendingOpen = null;
}

self.onmessage = (e: MessageEvent) => {
  const m = e.data as ToCore;
  if (!readyDone) queue.push(m);
  else handle(m);
};

init().then((w) => {
  memory = w.memory;
  core = new WebCore();
  readyDone = true;
  post({ t: 'ready' });
  for (const m of queue.splice(0)) handle(m);
});

