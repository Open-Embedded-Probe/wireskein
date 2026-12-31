// The core worker: the session (crates/wireskein-view through wasm-bindgen) lives here, so the screen's thread never
// waits on it. It applies the commands and pointer events the screen sends, answers each frame request with the wave
// panels' shapes, the lists' rows (when they changed) and the state (when it changed), and steps the jobs in what is
// left between the frame requests (frames first). Jobs that can run elsewhere go out: analyze and decode to a worker
// of their own (engine.worker.ts: the frames go on while they run; the compared recording's analysis to another, on
// its bytes), the made-up lines' summaries to summary workers (summary.worker.ts), their blocks appended here.

import init, { WebCore } from './wasm-pkg/wireskein_view_wasm.js';
import type { FrameReply, FrameRequest, ToCore } from './protocol';
import { usbReach } from './capture';
import { dropLink, giveUsb, onPlug, setKept } from './usb';
import { sendWasm, startWasm, takeWasm } from './wasm';

const post = (m: unknown, t: Transferable[] = []) => (self as unknown as Worker).postMessage(m, t);
let core: WebCore;
let memory: WebAssembly.Memory | null = null;
const queue: ToCore[] = [];
let readyDone = false;
// the module the page sent, handed on to the workers made here
let wasmMod: WebAssembly.Module | null = null;

// the engine: analyze and decode apart
let engine: Worker | null = null;
let engineBytes: { name: string; bytes: ArrayBuffer } | null = null;
// the bytes of the last file sent to open (the engine takes them once the core has opened them: at once, or once
// the question about the recording open is answered)
let pendingOpen: { name: string; bytes: ArrayBuffer } | null = null;
let lastGen = -1;
// the main recording's jobs taken for the engine, in turn: job id -> what is sent for it. One at a time goes, so a job
// that waits is let go without a word to the engine
const out = new Map<number, unknown>();
let engineUp = false; // it has its wasm (it says so once)
let running: number | null = null; // the job it runs

// the analyses of the recordings shown under the one open (the compared one, those captured with it): an engine each,
// opened on its bytes, by the generation it holds; and the jobs out, each with its recording's generation
const refEngines = new Map<number, Worker>();
const refOut = new Map<number, number>();

/** The next job waiting sent to the engine, once it is up and has none. */
function feed() {
  if (!engineUp || running !== null) return;
  const next = out.entries().next().value;
  if (!next) return;
  running = next[0];
  engine!.postMessage(next[1]);
}

/** An engine with the recording open, and nothing run in it (one still starting is that already). */
function newEngine() {
  if (!engine || engineUp) startEngine();
  if (engineBytes) engine!.postMessage({ t: 'bytes', name: engineBytes.name, bytes: engineBytes.bytes.slice(0) });
}
function startEngine() {
  engine?.terminate();
  engineUp = false;
  running = null;
  engine = sendWasm(new Worker(new URL('./engine.worker.ts', import.meta.url), { type: 'module' }), wasmMod);
  engine.onmessage = (e: MessageEvent) => {
    if (e.data.up) {
      engineUp = true;
      feed();
      return;
    }
    const m = e.data as { id: number; result: string; ms: number; mem: number; broke?: boolean };
    running = null;
    const wanted = out.delete(m.id);
    // (a fault in it: the ones that wait go to another, made anew)
    if (m.broke) newEngine();
    feed();
    if (!wanted) return;
    timings.engineMem = m.mem;
    const t0 = performance.now();
    core.finish_remote(m.id, m.result);
    stateDirty = true;
    timings.analysisTakeMs = performance.now() - t0;
    timings.analysisMs = m.ms;
    schedule();
  };
  // (it could not be started, or stopped outside a job: what waits is said to have failed, not left waiting)
  engine.onerror = (e) => {
    const ids = [...out.keys()];
    out.clear();
    engine?.terminate();
    engine = null;
    engineUp = false;
    running = null;
    failed(ids, e.message);
  };
}

/** Jobs of an engine that stopped, said to have failed. */
function failed(ids: number[], why: string) {
  console.error('engine worker:', why);
  for (const id of ids) core.finish_remote(id, JSON.stringify({ error: why || 'the engine stopped' }));
  stateDirty = true;
  schedule();
}

/** The engine of the recording of generation `gen` let go, with its bytes and the jobs it has. */
function dropRef(gen: number) {
  refEngines.get(gen)?.terminate();
  refEngines.delete(gen);
  for (const [id, g] of [...refOut]) if (g === gen) refOut.delete(id);
}

/** The engines of the recordings no longer shown let go. */
function dropGone() {
  if (!refEngines.size) return;
  const there = new Set(core.other_generations());
  for (const g of [...refEngines.keys()]) if (!there.has(g)) dropRef(g);
}

/** The engine for the recording of generation `gen` shown under the one open. */
function refEngineFor(gen: number): Worker {
  const has = refEngines.get(gen);
  if (has) return has;
  dropGone();
  const w = sendWasm(new Worker(new URL('./engine.worker.ts', import.meta.url), { type: 'module' }), wasmMod);
  w.onmessage = (e: MessageEvent) => {
    const m = e.data as { id: number; result: string; broke?: boolean };
    if (!refOut.delete(m.id)) return;
    core.finish_remote(m.id, m.result);
    if (m.broke) stopped('the engine stopped');
    stateDirty = true;
    schedule();
  };
  // (a fault in it: what it still has fails, and the next job makes another)
  const stopped = (why: string) => {
    if (refEngines.get(gen) !== w) return;
    const ids = [...refOut].filter(([, g]) => g === gen).map(([id]) => id);
    dropRef(gen);
    failed(ids, why);
  };
  w.onerror = (e) => stopped(e.message);
  const bytes = core.other_bytes(gen);
  w.postMessage({ t: 'bytes', name: core.other_name(gen), bytes: bytes.buffer }, [bytes.buffer]);
  refEngines.set(gen, w);
  return w;
}

const timings: Record<string, number | null> = {
  openMs: null,
  captureMs: null,
  analysisMs: null,
  analysisTakeMs: null,
  engineMem: null,
  longestStepMs: null,
  steps: null,
  stepsOver16Ms: null,
};

// the summaries the core can hand out (made-up lines): workers of their own, each line's job on the one with the
// fewest (`?summaryWorkers=N`; 0: all of them stepped here)
// (the page's parameter comes as the worker's name: its own location is its script's)
const nSummary = (() => {
  let want = NaN;
  try {
    want = Number((JSON.parse(self.name || '{}') as { summaryWorkers?: string }).summaryWorkers ?? NaN);
  } catch {
    /* none */
  }
  if (Number.isFinite(want) && want >= 0) return Math.min(8, Math.floor(want));
  return Math.min(3, Math.max(1, (navigator.hardwareConcurrency || 4) - 2));
})();
interface SummaryWorker {
  w: Worker;
  ids: Set<number>;
}
let summaryWorkers: SummaryWorker[] = [];
const summaryOf = new Map<number, SummaryWorker>(); // job id -> the worker that runs it

function newSummaryWorker(): SummaryWorker {
  const w = sendWasm(new Worker(new URL('./summary.worker.ts', import.meta.url), { type: 'module' }), wasmMod);
  const x: SummaryWorker = { w, ids: new Set() };
  x.w.onmessage = (e: MessageEvent) => {
    const m = e.data as { t: string; id: number; counts: Uint32Array; ends: Uint8Array; last: boolean; progress: number; error?: string };
    if (summaryOf.get(m.id) !== x) return;
    if (m.t === 'error' || m.last) {
      summaryOf.delete(m.id);
      x.ids.delete(m.id);
    }
    if (m.t === 'error') {
      console.error('summary worker:', m.error);
      core.fail_remote(m.id, m.error ?? 'summary worker');
    } else core.feed_remote(m.id, m.counts, m.ends, m.last, m.progress);
    stateDirty = true;
    schedule();
  };
  return x;
}

/** A summary job (`request`: `{"summary": ...}`) to the summary worker with the fewest. */
function runSummary(id: number, request: string) {
  while (summaryWorkers.length < nSummary) summaryWorkers.push(newSummaryWorker());
  const x = summaryWorkers.reduce((a, b) => (b.ids.size < a.ids.size ? b : a));
  x.ids.add(id);
  summaryOf.set(id, x);
  x.w.postMessage({ t: 'run', id, request });
}

/** The summary workers that ran a cancelled job stopped and made again as needed (their work let go; a job of
 * theirs not cancelled given back as failed). */
function cancelSummaries(ids: number[]) {
  const hit = new Set<SummaryWorker>();
  for (const id of ids) {
    const x = summaryOf.get(id);
    if (x) hit.add(x);
  }
  for (const x of hit) {
    x.w.terminate();
    for (const id of x.ids) {
      summaryOf.delete(id);
      if (!ids.includes(id)) core.fail_remote(id, 'its summary worker was stopped');
    }
  }
  if (hit.size) summaryWorkers = summaryWorkers.filter((x) => !hit.has(x));
}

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

/** What jobs made for the screen (an export to save, a file to keep, a notice) sent to it unasked. */
function deliveries() {
  let any = false;
  for (;;) {
    const d = core.take_delivery();
    if (!d) break;
    any = true;
    const r = JSON.parse(d);
    stateDirty = true;
    if (r.file) {
      const b = core.take_file();
      r.file.bytes = b.buffer;
      post({ t: 'delivery', v: r }, [b.buffer]);
    } else post({ t: 'delivery', v: r });
  }
  // (annotations written into the recording's bytes: the engine takes them)
  if (any) opened();
}

// A capture started: the core holds it (its session says "capturing" from the command on) and it is run here only
// once the state that says so has gone to the screen (with a frame's answer, or a state asked for), so the press
// is answered at once: the Capture buttons turn to "Stop" and the line of results says what runs before the work
// begins. A capture run inside the command that started it left the screen as it was until the recording was there.
// With no frame asked for (a tab behind), after a while all the same.
let captureWaits = false;
let captureTimer: ReturnType<typeof setTimeout> | null = null;
const CAPTURE_UNSEEN_MS = 300;
function wantCapture() {
  if (captureWaits || deviceOut || !readyDone || !core.capture_held()) return;
  // (one that waits on the browser - an OEP probe's: the screen goes on by itself while it runs)
  if (core.capture_apart()) return void runDevice();
  captureWaits = true;
  stateDirty = true;
  post({ t: 'changed' });
  captureTimer = setTimeout(runCapture, CAPTURE_UNSEEN_MS);
}
/** The state that says "capturing" was sent: the capture next (after the answer, in a turn of its own). */
function captureShown() {
  if (!captureWaits) return;
  if (captureTimer !== null) clearTimeout(captureTimer);
  captureTimer = setTimeout(runCapture, 0);
}
function runCapture() {
  captureTimer = null;
  if (!captureWaits) return;
  captureWaits = false;
  const t0 = performance.now();
  core.run_capture();
  timings.captureMs = performance.now() - t0;
  stateDirty = true;
  // its recording open: the engine takes its bytes, the analysis goes out
  opened();
  cancelled();
  post({ t: 'changed' });
  schedule();
  // (another one queued meanwhile: a repeat)
  wantCapture();
}

// A task that waits on the browser (a listing of the page's probes, a probe opened, a capture from it) runs apart from
// the core: its call is suspended whenever it waits, and this worker goes on with the frames and the commands (a press
// on Stop) meanwhile. One at a time.
let deviceOut = false;
/** a probe came or went while a task ran: listed again after it */
let plugged = false;
const LIVE_MS = 100;
async function runDevice() {
  const task = core.take_held();
  if (!task) return;
  deviceOut = true;
  stateDirty = true;
  const t0 = performance.now();
  const captures = task.captures();
  // how it goes and what it has taken so far, shown while it runs
  const live = captures
    ? setInterval(() => {
        core.pump_live();
        stateDirty = true;
        post({ t: 'changed' });
        schedule();
      }, LIVE_MS)
    : null;
  let broke: string | null = null;
  try {
    await task.run();
  } catch (e) {
    console.error('a device\'s task:', e);
    broke = String((e as Error)?.message ?? e);
  }
  if (live !== null) clearInterval(live);
  deviceOut = false;
  // (one that threw is still borrowed by the call that never returned: left there)
  if (broke === null) core.finish_held(task);
  else {
    dropLink();
    core.lost_held(broke);
  }
  if (captures) timings.captureMs = performance.now() - t0;
  stateDirty = true;
  opened();
  cancelled();
  post({ t: 'changed' });
  schedule();
  if (plugged) relist();
  else wantCapture();
}

/** The page's probes listed again (one plugged in or out, one given in the window); after the task running, if any. */
function relist() {
  plugged = deviceOut;
  if (deviceOut) return;
  core.apply(JSON.stringify({ Capture: 'Refresh' }));
  stateDirty = true;
  post({ t: 'changed' });
  wantCapture();
}

function pump() {
  if (!readyDone) return;
  wantCapture();
  deliveries();
  for (;;) {
    const r = core.take_remote();
    if (!r) break;
    const j = JSON.parse(r) as { id: number; part: number; request: unknown; ref: number | null };
    if (j.request && typeof j.request === 'object' && 'summary' in (j.request as object)) {
      runSummary(j.id, JSON.stringify(j.request));
      continue;
    }
    const run = { t: 'run', id: j.id, part: j.part, request: JSON.stringify(j.request) };
    if (j.ref !== null && j.ref !== undefined) {
      // one of the recordings under the one open: on its own bytes
      const w = refEngineFor(j.ref);
      refOut.set(j.id, j.ref);
      w.postMessage(run);
      continue;
    }
    if (!engine) newEngine();
    out.set(j.id, run);
    feed();
  }
  // frames first: while the screen asks for frames, the steps go only where they end before the next request is
  // due (the last request's time + the requests' period, less the longest step lately), so a request is answered
  // as it comes, not after a slice; once it is overdue (the screen's thread late), slices of 2 ms; with no frames
  // asked for, slices of 6 ms
  const t0 = performance.now();
  const now = performance.timeOrigin + t0;
  const framing = now - lastReqAt < 500;
  const due = lastReqAt + reqPeriod - 1;
  const overdue = framing && now + stepGuess >= due;
  const slice = !framing ? 6 : overdue ? 2 : Math.min(6, due - now - stepGuess);
  let more = core.step(0);
  while (more && performance.now() - t0 < slice) {
    const a = performance.now();
    more = core.step(1);
    stateDirty = true;
    // a step holds the worker (and the frames asked for meanwhile): the longest since the recording opened, and
    // how many held it longer than a frame at 60 Hz
    const ms = performance.now() - a;
    stepGuess = Math.max(ms, stepGuess * 0.95);
    timings.longestStepMs = Math.max(timings.longestStepMs ?? 0, ms);
    timings.steps = (timings.steps ?? 0) + 1;
    timings.stepsOver16Ms = (timings.stepsOver16Ms ?? 0) + (ms > 16 ? 1 : 0);
  }
  if (more) schedule();
  checkApi();
  wantEvents();
}

// What changed, told to the screen as events (crates/wireskein-view events.rs, as the desktop app's
// `GET /api/events`): looked at a while after anything happened (at most every 100 ms), again while some are held
// back by the throttle.
let evTimer: ReturnType<typeof setTimeout> | null = null;
function wantEvents(ms = 100) {
  if (evTimer === null) evTimer = setTimeout(pollEvents, ms);
}
function pollEvents() {
  evTimer = null;
  // the rules of automated actions on what happened: what they changed drawn at once (the screen asks for no frame
  // while nothing moves, so it is told)
  if (core.automate(Date.now() / 1e3) > 0) {
    stateDirty = true;
    post({ t: 'changed' });
    // what they made (a notice, a sound) taken at once, a tab behind's too (no frame asks for it there)
    schedule();
  }
  const r = JSON.parse(core.events(performance.now() / 1e3)) as { events: unknown[]; pending: boolean };
  if (r.events.length) post({ t: 'events', v: r.events });
  if (r.pending) wantEvents(260);
}

// An automation request waiting for the jobs it started (`"wait": true`): answered once they are done here and in
// the engines, or at its time.
let apiWait: { id: number; until: number } | null = null;
function checkApi() {
  if (!apiWait) return;
  const late = performance.now() >= apiWait.until;
  const r = core.api_waiting(out.size > 0 || refOut.size > 0 || summaryOf.size > 0, late);
  if (!r) return;
  post({ t: 'res', id: apiWait.id, v: JSON.parse(r) });
  apiWait = null;
}

function cancelled() {
  const ids = Array.from(core.take_cancelled_remote());
  cancelSummaries(ids);
  // the engine that runs a cancelled job is made again (its work let go), for the jobs that wait (an export asked
  // for); the other one's go on
  for (const id of ids) {
    if (out.delete(id) && id === running) newEngine();
  }
  feed();
  // (and once a recording under it is closed, its engine with its bytes let go)
  for (const id of ids) {
    const g = refOut.get(id);
    if (g !== undefined) dropRef(g);
  }
  dropGone();
}

// the frame requests' times (epoch ms) and their period (the screen's, or longer when frames come slower)
let lastReqAt = 0;
let reqPeriod = 16.7;
/** about how long a job step takes here lately (its longest, fading) */
let stepGuess = 1;

let lastState = '';
let stateDirty = true;
let framesSinceState = 0;
const lastLists = new Map<number, string>();
function frame(req: FrameRequest) {
  const t0 = performance.now();
  const wait = req.sent ? Math.max(0, performance.timeOrigin + t0 - req.sent) : 0;
  if (req.sent) {
    const gap = req.sent - lastReqAt;
    if (gap > 0 && gap < 500) reqPeriod = reqPeriod * 0.8 + gap * 0.2;
    lastReqAt = req.sent;
  }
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
  const tl = performance.now();
  // a list's rows only when they changed (the screen lays out none of them again); a list not asked for (its panel
  // closed) is sent whole when it is asked for again
  for (const id of lastLists.keys()) if (!req.lists.some((l) => l.id === id)) lastLists.delete(id);
  const lists = req.lists.map((l) => {
    const json = core.list(l.id, l.first, l.count);
    if (lastLists.get(l.id) === json) return { id: l.id, json: null };
    lastLists.set(l.id, json);
    return { id: l.id, json };
  });
  const ts = performance.now();
  // the state made again (in the wasm, as JSON) only when something may have changed it: a message other than a
  // frame, a job's step or block, an answer from a worker; else every 8th frame (what a frame alone changes: the
  // time under a still pointer while the view moves)
  let state: string | null = null;
  let shown = false;
  if (stateDirty || ++framesSinceState >= 8) {
    stateDirty = false;
    framesSinceState = 0;
    const st = core.state();
    state = st !== lastState ? st : null;
    lastState = st;
    shown = true;
  }
  const te = performance.now();
  const reply: FrameReply = {
    t: 'frame',
    seq: req.seq,
    views,
    lists,
    state,
    busy: core.busy() || out.size > 0 || refOut.size > 0 || summaryOf.size > 0,
    ms: { worker: performance.now() - t0, wasm: wasmMs, wait, state: te - ts, lists: ts - tl },
    mem: { wasm: memory?.buffer.byteLength ?? 0, summaries: core.summary_bytes() },
    timings,
  };
  post(reply, tr);
  if (shown) captureShown();
}

function handle(m: ToCore) {
  // (a frame and a question of what fits change nothing of the state)
  if (!['frame', 'fit', 'together', 'laid', 'sets'].includes(m.t)) stateDirty = true;
  const reply = (v: unknown, t: Transferable[] = []) => {
    if (m.id !== undefined) post({ t: 'res', id: m.id, v }, t);
  };
  // an outcome with a file to keep (a recording with its markers written in): its bytes go with it
  const replyOutcome = (json: string) => {
    const r = JSON.parse(json);
    if (r.file) {
      const b = core.take_file();
      r.file.bytes = b.buffer;
      // (the files saved with it first: the tab may be let go once this is answered)
      deliveries();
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
    case 'typed':
      replyOutcome(core.typed(m.edit, m.text));
      break;
    case 'kept':
      setKept(m.kept);
      break;
    case 'stretch':
      core.stretch(m.percent);
      break;
    case 'fit':
      reply(JSON.parse(core.fit(JSON.stringify(m.asked))));
      break;
    case 'together':
      reply(JSON.parse(core.together(JSON.stringify(m.names), new Uint8Array(m.bytes), new Uint32Array(m.sizes))));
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
    case 'beside':
      replyOutcome(core.open_beside_bytes(m.name, new Uint8Array(m.bytes), m.origin));
      break;
    case 'laid':
      reply(JSON.parse(core.laid(m.name, new Uint8Array(m.bytes))));
      break;
    case 'sets':
      reply(JSON.parse(core.sets(JSON.stringify(m.laid))));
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
    case 'protocol_tables':
      reply(core.protocol_tables());
      break;
    case 'draft_templates':
      reply(JSON.parse(core.draft_templates()));
      break;
    case 'draft_text':
      reply(JSON.parse(core.draft_text(m.path, m.text, m.cursor)));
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
    case 'captures':
      core.captures_seen(m.n);
      break;
    case 'captureHandoff': {
      // the capture started while a recording was open, once, as the command for a new tab's core
      const c = core.take_capture_handoff();
      reply(c ? { ok: true, cmd: JSON.parse(c) } : { ok: false });
      break;
    }
    case 'tabRange': {
      // the range asked to be opened in a tab of its own, once (no bytes: none was asked)
      try {
        const bytes = core.take_tab_bytes(m.capId);
        if (bytes.length) reply({ ok: true, name: core.range_name(), bytes: bytes.buffer }, [bytes.buffer]);
        else reply({ ok: false });
      } catch (e) {
        reply({ ok: false, error: String((e as Error).message ?? e) });
      }
      break;
    }
    case 'markerFile': {
      // "a file per marker": how many (i < 0), or the i-th
      try {
        if (m.i < 0) reply({ ok: true, n: core.marker_files() });
        else {
          const bytes = core.marker_file_bytes(m.i, m.capId);
          reply({ ok: true, name: core.range_name(), bytes: bytes.buffer }, [bytes.buffer]);
        }
      } catch (e) {
        reply({ ok: false, error: String((e as Error).message ?? e) });
      }
      break;
    }
    case 'state':
      // (a capture started by the command before is held by now: this state says "capturing")
      wantCapture();
      if (m.take) {
        // the screen keeps this one: what the frames tell next is told against it
        lastState = core.state();
        reply(JSON.parse(lastState));
      } else reply(JSON.parse(core.state()));
      captureShown();
      break;
    case 'delayRows':
      reply(JSON.parse(core.delay_rows(m.first, m.count)));
      break;
    case 'periodRows':
      reply(JSON.parse(core.period_rows(m.first, m.count)));
      break;
    case 'fresh':
      // this tab brought to the front: the screen holds another tab's lists and state, so all of them go again
      lastLists.clear();
      lastState = '';
      break;
    case 'terminal':
      reply(JSON.parse(core.terminal(m.term, m.first, m.count)));
      break;
    case 'termText':
      reply(core.terminal_text(m.term));
      break;
    case 'api': {
      // the desktop app's automation API as the core answers it (wireskein_view::remote)
      const r = JSON.parse(core.api(m.method, m.path, m.query, new TextEncoder().encode(m.body ?? '')));
      if (r.wait && m.id !== undefined) {
        const s = Math.min(Math.max(Number(m.timeout ?? 600), 0), 600);
        apiWait = { id: m.id, until: performance.now() + s * 1e3 };
        setTimeout(schedule, s * 1e3 + 5);
        // what it started may be done already (`pump` answers it)
        break;
      }
      reply(r);
      break;
    }
    case 'shot': {
      // a wave view drawn apart for a picture: its shapes and texts (the screen paints them)
      try {
        const inst = core.shot(m.view ?? -1, m.query ?? '', m.w, m.h, m.charPx);
        reply({ ok: true, inst, json: core.frame_json() }, [inst.buffer]);
      } catch (e) {
        reply({ ok: false, error: String((e as Error).message ?? e) });
      }
      break;
    }
  }
  opened();
  cancelled();
  wantCapture();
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
  // (the page's module first: not a message of the session)
  if (takeWasm(e.data)) return;
  const m = e.data as ToCore;
  if (!readyDone) queue.push(m);
  else handle(m);
};

startWasm(async (x) => {
  const w = await init(x);
  wasmMod = x?.module_or_path ?? null;
  return w;
}).then((w) => {
  memory = w.memory;
  core = new WebCore();
  core.set_summaries_apart(nSummary > 0);
  // the probes the user gave the page, beside the demo device
  if (usbReach() === 'ok') {
    giveUsb((unit, text) => post({ t: 'session', v: { unit, text } }));
    core.give_usb();
    onPlug(relist);
  }
  readyDone = true;
  // (the first look at the session tells nothing: what is there from now on is told)
  core.events(performance.now() / 1e3);
  post({ t: 'ready' });
  for (const m of queue.splice(0)) handle(m);
});

