// A summary worker: lines' summaries built apart from the core worker (crates/wireskein-view-wasm `WebSummary`), for
// the lines the core can describe (a made-up line: its changes made from a hash, the summaries' heaviest part). The
// core worker hands each such line's job here and appends the level-0 buckets sent back to the summary the views
// read (`WebCore::feed_remote`), so its frames never wait on the build. Its jobs are stepped in turn, a slice of a
// few ms at a time, their buckets sent at the end of each slice (transferred, not copied).

import init, { WebSummary } from './wasm-pkg/wireskein_view_wasm.js';
import { startWasm, takeWasm } from './wasm';

interface Run {
  id: number;
  s: WebSummary;
}
const post = (m: unknown, t: Transferable[] = []) => (self as unknown as Worker).postMessage(m, t);
const jobs: Run[] = [];
const queue: { id: number; request: string }[] = [];
let ready = false;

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
  slice();
};

function start(id: number, request: string) {
  try {
    jobs.push({ id, s: new WebSummary(request) });
  } catch (e) {
    post({ t: 'error', id, error: String((e as Error).message ?? e) });
  }
}

function slice() {
  const t0 = performance.now();
  const touched = new Set<Run>();
  let done: Run[] = [];
  // one block of each job in turn, for a slice of ~8 ms (the sends are a few each slice)
  while (jobs.length && performance.now() - t0 < 8) {
    for (const j of jobs) {
      touched.add(j);
      if (!j.s.step()) done.push(j);
    }
    if (done.length) {
      for (const j of done) jobs.splice(jobs.indexOf(j), 1);
      done = [];
    }
  }
  for (const j of touched) {
    const counts = j.s.take_counts();
    const ends = j.s.take_ends();
    const last = j.s.last();
    post({ t: 'piece', id: j.id, counts, ends, last, progress: j.s.fraction() }, [counts.buffer, ends.buffer]);
    if (last) j.s.free();
  }
  if (jobs.length) schedule();
}

self.onmessage = (e: MessageEvent) => {
  if (takeWasm(e.data)) return;
  const m = e.data as { t: 'run'; id: number; request: string };
  if (m.t !== 'run') return;
  if (!ready) queue.push(m);
  else {
    start(m.id, m.request);
    schedule();
  }
};

// (from the module the core worker sends first)
startWasm(init).then(() => {
  ready = true;
  for (const m of queue.splice(0)) start(m.id, m.request);
  schedule();
});
