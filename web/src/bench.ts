// The bench (`&bench=1`, `&report=1` to send the result to tools/serve.mjs): the prototype's script (gui study §10,
// §17.4) on the first waveform view, so the numbers compare: once the recording is read (its summaries and its
// analysis), 8 zooms (the whole recording, then 10x steps) x 96 frames each moved 7 px a frame, then a zoom sweep from
// the whole recording in at 6 % a frame (new tiles all the time). The core sets each frame's view
// (`Core::bench_view`, the desktop app's). The frame times are between frames drawn (bound to the screen's refresh in
// a browser: 60 fps at most on a 60 Hz screen); "waveform CPU" is the frame made in the core worker (wasm) and drawn
// here (the GPU's commands and the texts' canvas).

import { createSignal } from 'solid-js';
import { benchQueue, onFrame, onPresent, perf, setContinuous, st } from './core';
import { gpuInfo } from './gpu';
import type { FrameJson } from './protocol';

export const [benchText, setBenchText] = createSignal('');
const params = new URLSearchParams(location.search);

/** When the recording began to open (`?file=`: before the fetch), and when its parts came. */
export const opening = { t0: 0, readMs: null as number | null, summariesAt: null as number | null, analysisAt: null as number | null };

/** `?report=1`: what the page measured sent to tools/serve.mjs (POST /report), for a browser whose console is out
 * of reach. */
export function report(what: string, data: object) {
  if (params.get('report') !== '1') return;
  const body = JSON.stringify({ what, ua: navigator.userAgent, webgpu: 'gpu' in navigator, ...data });
  fetch('./report', { method: 'POST', body }).catch(() => {});
}

/** Watches the opening: the summaries and the analysis in; `window.__ready` once both are (tools/bench.mjs). */
export function watchOpening() {
  onFrame(() => {
    const s = st();
    if (!s?.doc || !opening.t0) return;
    const now = performance.now();
    if (opening.summariesAt === null && s.doc.summary >= 1) opening.summariesAt = now;
    if (opening.analysisAt === null && (s.claims || s.progress.analysis >= 1) && !s.busy) opening.analysisAt = now;
    if (opening.summariesAt !== null && opening.analysisAt !== null && perf.firstPaint !== null)
      (window as unknown as { __ready: boolean }).__ready = true;
  });
}

type Phase = { k: 'wait' } | { k: 'zoom'; zi: number; f: number } | { k: 'sweep'; f: number } | { k: 'done' };

export function startBench(renderer: () => string) {
  let phase: Phase = { k: 'wait' };
  const zooms = [1, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7];
  // frame times: between animation frames that showed a new picture (what the screen shows); `answers`: between the
  // core worker's answers coming in (bound to the frame loop but not to the screen: their jitter is the round trip's)
  let samples: number[] = [];
  let answers: number[] = [];
  let rt: number[] = [];
  let wait: number[] = [];
  let work: number[] = [];
  let stMs: number[] = [];
  let wave: number[] = [];
  let wasm: number[] = [];
  let collecting = false;
  let lastPresent = 0;
  onPresent((ts) => {
    if (collecting && lastPresent) samples.push(ts - lastPresent);
    lastPresent = ts;
  });
  // the page's main thread held over 50 ms (Chrome's long tasks) while the bench runs
  const long: number[] = [];
  try {
    new PerformanceObserver((l) => {
      if (phase.k === 'zoom' || phase.k === 'sweep') for (const e of l.getEntries()) long.push(e.duration);
    }).observe({ type: 'longtask', buffered: false });
  } catch {
    /* no long tasks here */
  }
  const timing = () =>
    `${pct(rt, 0.5).toFixed(1)} / ${pct(rt, 0.95).toFixed(1)} / ${Math.max(...rt).toFixed(1)} | ${pct(wait, 0.95).toFixed(1)} / ${Math.max(...wait).toFixed(1)}, ${pct(work, 0.95).toFixed(2)}`;
  const lines: string[] = [];
  const openRt: number[] = [];
  const openWait: number[] = [];
  const openWork: number[] = [];
  const t0 = performance.now();
  let last = 0;
  let width = 1000;
  setContinuous(true);
  const pct = (s: number[], q: number) => {
    const a = [...s].sort((x, y) => x - y);
    return a[Math.floor((a.length - 1) * q)] ?? NaN;
  };
  const avg = (s: number[]) => s.reduce((a, b) => a + b, 0) / Math.max(1, s.length);
  const sec = (ms: number | null) => (ms === null ? '-' : ((ms - opening.t0) / 1e3).toFixed(2) + ' s');
  onFrame((r, roundTrip) => {
    const s = st();
    const now = performance.now();
    const dt = now - last;
    last = now;
    if (!s?.doc || phase.k === 'done') return;
    const v = r.views[0];
    if (v) {
      const a = (v.frame ?? (JSON.parse(v.json) as FrameJson)).areas;
      if (a) width = a.w - a.plot_l;
    }
    const n = s.doc.n_ticks as number;
    const lastWave = r.ms.wasm + perf.last.draw;
    if (phase.k === 'wait') {
      // while it opens (the summaries and the analysis made): how long the frames waited on the core worker
      openRt.push(roundTrip);
      openWait.push(r.ms.wait);
      openWork.push(r.ms.worker);
      const ready = opening.summariesAt !== null && opening.analysisAt !== null;
      if (ready || now - t0 > 600_000) {
        const d = s.doc;
        lines.push(
          `# ${d.title} (${d.lines.length} lines, ${d.changes} changes, ${d.n_ticks} ticks): first paint ${perf.firstPaint !== null ? (perf.firstPaint - opening.t0).toFixed(0) : '-'} ms, ` +
            `read ${opening.readMs?.toFixed(0) ?? '-'} ms + parse ${perf.timings.openMs?.toFixed(0) ?? '-'} ms, summaries ${sec(opening.summariesAt)}, ` +
            `analysis ${sec(opening.analysisAt)} (the engine's worker ${perf.timings.analysisMs !== null && perf.timings.analysisMs !== undefined ? (perf.timings.analysisMs / 1e3).toFixed(2) + ' s' : '-'}, ` +
            `taken in ${perf.timings.analysisTakeMs?.toFixed(0) ?? '-'} ms), the core worker's longest job step ${perf.timings.longestStepMs?.toFixed(0) ?? '-'} ms, renderer ${renderer()}${gpuInfo ? ' (' + gpuInfo + ')' : ''}`,
        );
        lines.push(
          `while it opened: ${openRt.length} frames, round trip ms p50 ${pct(openRt, 0.5).toFixed(1)}, p95 ${pct(openRt, 0.95).toFixed(1)}, max ${Math.max(0, ...openRt).toFixed(1)}; ` +
            `the worker's wait ms p50 ${pct(openWait, 0.5).toFixed(1)}, p95 ${pct(openWait, 0.95).toFixed(1)}, work ms p50 ${pct(openWork, 0.5).toFixed(1)}, p95 ${pct(openWork, 0.95).toFixed(1)}`,
        );
        console.log(`bench: ${lines[lines.length - 1]}`);
        lines.push(
          '| ticks/px | fps (median) | frame ms p50 / p95 | waveform CPU ms (of which wasm) | answers ms p50 / p95 | round trip ms p50 / p95 / max | worker: wait ms p95 / max, work ms p95 |',
        );
        lines.push('|---|---|---|---|---|---|---|');
        phase = { k: 'zoom', zi: 0, f: 0 };
        benchQueue.push({ zoom: zooms[0], frame: 0, sweep: false });
        console.log(`bench: ${lines[0]}`);
      }
      return;
    }
    if (phase.k === 'zoom') {
      const { zi, f } = phase;
      if (f > 5) {
        answers.push(dt);
        rt.push(roundTrip);
        wait.push(r.ms.wait);
        work.push(r.ms.worker);
        wave.push(lastWave);
        wasm.push(r.ms.wasm);
      }
      collecting = f >= 5 && f < 95;
      if (f >= 95) {
        const tpp = n / width / zooms[zi];
        lines.push(
          `| ${tpp.toFixed(3)} | ${(1000 / pct(samples, 0.5)).toFixed(0)} | ${pct(samples, 0.5).toFixed(1)} / ${pct(samples, 0.95).toFixed(1)} | ${avg(wave).toFixed(2)} (${avg(wasm).toFixed(2)}) | ` +
            `${pct(answers, 0.5).toFixed(1)} / ${pct(answers, 0.95).toFixed(1)} | ${timing()} |`,
        );
        console.log(`bench: ${lines[lines.length - 1]}`);
        samples = [];
        answers = [];
        rt = [];
        wait = [];
        work = [];
        wave = [];
        wasm = [];
        phase = zi + 1 < zooms.length && zooms[zi + 1] <= (n * 20) / width ? { k: 'zoom', zi: zi + 1, f: 0 } : { k: 'sweep', f: 0 };
      } else phase = { k: 'zoom', zi, f: f + 1 };
      if (phase.k === 'zoom') benchQueue.push({ zoom: zooms[phase.zi], frame: phase.f, sweep: false });
      else benchQueue.push({ zoom: 1, frame: 0, sweep: true });
      return;
    }
    if (phase.k === 'sweep') {
      const { f } = phase;
      if (f > 3) {
        answers.push(dt);
        rt.push(roundTrip);
        wait.push(r.ms.wait);
        work.push(r.ms.worker);
        stMs.push(r.ms.state + r.ms.lists);
        wave.push(lastWave);
      }
      collecting = f >= 3;
      const tpp = n / width / Math.pow(1.06, f);
      if (f >= 240 || tpp < 0.05) {
        lines.push(
          `zoom sweep (6 %/frame): frame ms p50 ${pct(samples, 0.5).toFixed(1)}, p95 ${pct(samples, 0.95).toFixed(1)}, max ${Math.max(...samples).toFixed(1)}; waveform CPU ms ${avg(wave).toFixed(2)} avg, ${Math.max(...wave).toFixed(2)} max`,
        );
        collecting = false;
        const [rtp, wk] = timing().split(' | ');
        lines.push(
          `zoom sweep answers: ms p50 ${pct(answers, 0.5).toFixed(1)}, p95 ${pct(answers, 0.95).toFixed(1)}, max ${Math.max(...answers).toFixed(1)}; ` +
            `round trip ms p50 / p95 / max ${rtp}; the worker's wait ms p95 / max, work ms p95 ${wk}; of its work the state and the lists ms ${avg(stMs).toFixed(2)} avg`,
        );
        lines.push(
          `long tasks on the page's main thread: ${long.length}, longest ${long.length ? Math.max(...long).toFixed(0) : 0} ms, ` +
            `${long.reduce((a, b) => a + b, 0).toFixed(0)} ms in all`,
        );
        const heap = (performance as unknown as { memory?: { usedJSHeapSize: number } }).memory?.usedJSHeapSize;
        lines.push(
          `memory: summaries ${(perf.mem.summaries / 1e6).toFixed(0)} MB, core worker's wasm ${(perf.mem.wasm / 1e6).toFixed(0)} MB, ` +
            `engine worker's wasm ${perf.timings.engineMem ? (perf.timings.engineMem / 1e6).toFixed(0) + ' MB' : '-'}, JS heap ${heap ? (heap / 1e6).toFixed(0) + ' MB' : '-'}`,
        );
        phase = { k: 'done' };
        setContinuous(false);
        const text = lines.join('\n') + '\n';
        console.log(text);
        setBenchText(text);
        (window as unknown as { __bench: string }).__bench = text;
        report('bench', { text });
      } else {
        phase = { k: 'sweep', f: f + 1 };
        benchQueue.push({ zoom: 1, frame: f + 1, sweep: true });
      }
    }
  });
}
