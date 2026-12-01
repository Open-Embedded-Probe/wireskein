// The bench (`&bench=1`, `&report=1` to send the result to tools/serve.mjs): the prototype's script (gui study §10,
// §17.4) on the first waveform view, so the numbers compare: once the recording is read (its summaries and its
// analysis), 8 zooms (the whole recording, then 10x steps) x 96 frames each moved 7 px a frame, then a zoom sweep from
// the whole recording in at 6 % a frame (new tiles all the time). The core sets each frame's view
// (`Core::bench_view`, the desktop app's). The frame times are between frames drawn (bound to the screen's refresh in
// a browser: 60 fps at most on a 60 Hz screen); "waveform CPU" is the frame made in the core worker (wasm) and drawn
// here (the GPU's commands and the texts' canvas).

import { createSignal } from 'solid-js';
import { benchQueue, onFrame, perf, setContinuous, st } from './core';
import { gpuInfo } from './gpu';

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
  let samples: number[] = [];
  let wave: number[] = [];
  let wasm: number[] = [];
  const lines: string[] = [];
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
  onFrame((r) => {
    const s = st();
    const now = performance.now();
    const dt = now - last;
    last = now;
    if (!s?.doc || phase.k === 'done') return;
    const v = r.views[0];
    if (v) {
      const a = JSON.parse(v.json).areas;
      if (a) width = a.w - a.plot_l;
    }
    const n = s.doc.n_ticks as number;
    const lastWave = r.ms.wasm + perf.last.draw;
    if (phase.k === 'wait') {
      const ready = opening.summariesAt !== null && opening.analysisAt !== null;
      if (ready || now - t0 > 600_000) {
        const d = s.doc;
        lines.push(
          `# ${d.title} (${d.lines.length} lines, ${d.changes} changes, ${d.n_ticks} ticks): first paint ${perf.firstPaint !== null ? (perf.firstPaint - opening.t0).toFixed(0) : '-'} ms, ` +
            `read ${opening.readMs?.toFixed(0) ?? '-'} ms + parse ${perf.timings.openMs?.toFixed(0) ?? '-'} ms, summaries ${sec(opening.summariesAt)}, ` +
            `analysis ${sec(opening.analysisAt)} (the engine's worker ${perf.timings.analysisMs !== null && perf.timings.analysisMs !== undefined ? (perf.timings.analysisMs / 1e3).toFixed(2) + ' s' : '-'}, ` +
            `taken in ${perf.timings.analysisTakeMs?.toFixed(0) ?? '-'} ms), the core worker's longest job step ${perf.timings.longestStepMs?.toFixed(0) ?? '-'} ms, renderer ${renderer()}${gpuInfo ? ' (' + gpuInfo + ')' : ''}`,
        );
        lines.push('| ticks/px | fps (median) | frame ms p50 / p95 | waveform CPU ms (of which wasm) |');
        lines.push('|---|---|---|---|');
        phase = { k: 'zoom', zi: 0, f: 0 };
        benchQueue.push({ zoom: zooms[0], frame: 0, sweep: false });
        console.log(`bench: ${lines[0]}`);
      }
      return;
    }
    if (phase.k === 'zoom') {
      const { zi, f } = phase;
      if (f > 5) {
        samples.push(dt);
        wave.push(lastWave);
        wasm.push(r.ms.wasm);
      }
      if (f >= 95) {
        const tpp = n / width / zooms[zi];
        lines.push(`| ${tpp.toFixed(3)} | ${(1000 / pct(samples, 0.5)).toFixed(0)} | ${pct(samples, 0.5).toFixed(1)} / ${pct(samples, 0.95).toFixed(1)} | ${avg(wave).toFixed(2)} (${avg(wasm).toFixed(2)}) |`);
        console.log(`bench: ${lines[lines.length - 1]}`);
        samples = [];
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
        samples.push(dt);
        wave.push(lastWave);
      }
      const tpp = n / width / Math.pow(1.06, f);
      if (f >= 240 || tpp < 0.05) {
        lines.push(
          `zoom sweep (6 %/frame): frame ms p50 ${pct(samples, 0.5).toFixed(1)}, p95 ${pct(samples, 0.95).toFixed(1)}, max ${Math.max(...samples).toFixed(1)}; waveform CPU ms ${avg(wave).toFixed(2)} avg, ${Math.max(...wave).toFixed(2)} max`,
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
