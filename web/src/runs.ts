// A test run open in a tab: its captures opened as asked for, and its verification (every expectation judged on them)
// given to the core when it comes. From `wireskein gui` (`?run=`: the server reads the run's folder and verifies it),
// or from the folder itself, chosen or dropped here: read and verified in the page (`verify.worker.ts`), nothing sent.

import { createSignal } from 'solid-js';
import { activeKey, cmdOf, openRunCaptureBytes, pageWasm, requestDraw, requestTab, sayNotOpened, served, setLastError, st, t, tabsShown, tabStateNow, tabToOpenIn } from './core';
import { keepEtag, openEach, openFiles, openedAt, originOf } from './files';
import { asFile, type Folder, pickFolder } from './places';
import { lately } from './recent';
import { sendWasm } from './wasm';

/** How far a run's verification is: the run's name, 0 to 1 (`JUDGED` once its expected sections are judged, as the
 * desktop app's), the expected sections judged and in all. */
export interface RunProgress {
  dir: string;
  progress: number;
  judged: [number, number];
}
const JUDGED = 0.75;

/** What `RunVerified` takes: verify's results and summary, the run's sections; or why there is none. */
type Report = { results?: unknown[]; summary?: unknown; sections?: unknown[]; error?: string };

/** The run of a tab, and where its captures are read from. */
interface Run {
  dir: string;
  captures: string[];
  read(k: number): Promise<{ bytes: ArrayBuffer; origin: string } | { error: string }>;
  /** Its verification stopped (the tab opened another, or is gone). */
  stop(): void;
}
const runs = new Map<number, Run>();

const [progress, setProgress] = createSignal<Record<number, RunProgress>>({});
/** The verification going on in the tab in front. */
export const runProgress = (): RunProgress | null => progress()[activeKey()] ?? null;
/** The last progress a verification gave (kept once it is done: drivers read it, tools/smoke.mjs). */
export let runProgressLast: RunProgress | null = null;

/** Whether the tab still has that run (not closed, no other opened in it). */
const still = (tab: number, run: Run) =>
  runs.get(tab) === run && tabsShown().some((x) => x.key === tab) && (tab !== activeKey() || st()?.run?.dir === run.dir);

/** The run just opened in tab `tab`: its first capture shown, and verified meanwhile (`verify`: the report,
 * or null when it was stopped). */
async function hold(tab: number, run: Run, first: number | null, verify: (tell: (p: RunProgress) => boolean) => Promise<Report | null>) {
  // (the state with the run in it: what `still` looks at)
  await tabStateNow(tab);
  runs.get(tab)?.stop();
  runs.set(tab, run);
  if (first !== null) await openRunCapture(first, -1, tab);
  const tell = (p: RunProgress) => {
    if (!still(tab, run)) return false;
    runProgressLast = p;
    setProgress((all) => ({ ...all, [tab]: p }));
    return true;
  };
  tell({ dir: run.dir, progress: 0, judged: [0, 0] });
  void verify(tell)
    .catch((e): Report => ({ error: String(e) }))
    .then(async (r) => {
      if (runs.get(tab) !== run) return;
      setProgress(({ [tab]: _, ...rest }) => rest);
      if (!r || !still(tab, run)) return;
      const report = { results: r.results ?? [], summary: r.summary ?? {} };
      await requestTab(tab, { t: 'cmd', cmd: { RunVerified: { dir: run.dir, report, sections: r.sections ?? [], error: r.error ?? null } } });
      requestDraw();
    });
}

/** Capture `k` of the run open in tab `tab` (the one in front when not given; its part numbered `part` in the file; the first when not given). */
export async function openRunCapture(k: number, part = -1, tab = activeKey()) {
  const run = runs.get(tab);
  if (!run || k >= run.captures.length) return setLastError(t('web.run_native'));
  const r = await run.read(k);
  if ('error' in r) return setLastError(t('file.unread').replace('{name}', run.captures[k]).replace('{why}', r.error));
  // (the tab closed, or another run opened in it, while it was read)
  if (!still(tab, run)) return;
  return openRunCaptureBytes(tab, k, run.captures[k], r.bytes, part, r.origin);
}

// ------------------------------------------------------------------------------------------------ of the server

/** A run served by `wireskein gui` (`?run=DIR`): run.json's captures at once and the first opened; the verification
 * the server makes (the long part) given to the core when it comes, as the desktop app verifies in the background. */
export async function openRun(dir: string) {
  if (!served()?.runs) return setLastError(t('web.run_native'));
  const q = '?dir=' + encodeURIComponent(dir);
  // a run opens in a tab of its own too (the one in front when it holds nothing)
  const tab = await tabToOpenIn();
  const r = await fetch('/api/run' + q);
  const j = r.ok || r.status === 422 ? await r.json().catch(() => null) : null;
  if (!j || j.error) return setLastError(`${dir}: ${j?.error ?? r.status}`);
  const o = await cmdOf(tab, { OpenRunGiven: { dir: j.dir, captures: j.captures } });
  if (!o.ok) return;
  const urls = j.urls as (string | null)[];
  let job: string | null = null;
  const run: Run = {
    dir: j.dir,
    captures: j.captures,
    async read(k) {
      const url = urls[k];
      if (!url) return { error: t('file.missing') };
      const r = await fetch(url);
      if (!r.ok) return { error: String(r.status) };
      keepEtag(url, r);
      return { bytes: await r.arrayBuffer(), origin: originOf(url) ?? '' };
    },
    stop: () => void (job && fetch('/api/run/report?job=' + job + '&cancel=1').catch(() => {})),
  };
  // the report made in the background and polled for its progress where the server can (API 4), else asked for at
  // once (it answers when it is done)
  await hold(tab, run, j.first, async (tell) => {
    if ((served()?.api ?? 0) < 4) {
      const x = await fetch('/api/run/report' + q);
      return x.ok ? x.json() : { error: `${x.status}` };
    }
    const s = await fetch('/api/run/report' + q + '&progress=1');
    if (!s.ok) return { error: `${s.status}` };
    job = (await s.json()).job as string;
    for (;;) {
      const x = await fetch('/api/run/report?job=' + job);
      if (!x.ok) return { error: `${x.status}` };
      const at = await x.json();
      const on = tell({ dir: j.dir, progress: at.progress, judged: at.judged });
      if (at.finished) return at;
      if (!on) {
        run.stop();
        return null;
      }
      await new Promise((r) => setTimeout(r, 250));
    }
  });
}

// ------------------------------------------------------------------------------------------------ of a folder

/** The recordings a folder may hold to be opened all at once, each in a tab. */
const MANY = 16;

/** Whether a `.bin` is an instrument's (Logic 2's, a Keysight's, a RIGOL's, a Siglent's), not a firmware, by how it
 * begins; what reads it looks closer (wireskein-io's `waves::kind_of`). */
async function instruments(f: Folder, name: string): Promise<boolean> {
  const at = await f.file(name);
  if (!at) return false;
  const head = new TextDecoder('latin1').decode(await (await asFile(at)).slice(0, 8).arrayBuffer());
  return /^(<SALEAE>|[AR]G\d\d|\x04\0\0\0)/.test(head);
}

/** A folder chosen or dropped: the test run in it (its run.json), else the recordings directly in it, each in a tab
 * of its own. Gives why nothing opened, or null. */
export async function openFolder(f: Folder): Promise<string | null> {
  const no = async (key: string, n = 0) => {
    const tab = await tabToOpenIn();
    const why = t('file.unread').replace('{name}', f.name).replace('{why}', t(key).replace('{n}', String(n)));
    sayNotOpened(why, tab);
    return why;
  };
  const json = await f.file('run.json');
  if (json) return openRunIn(f, await (await asFile(json)).text());
  const names: string[] = [];
  for (const n of await f.names())
    if (/\.(wireskein|sr|vcd|csv|isf|trc)$/i.test(n) || (/\.bin$/i.test(n) && (await instruments(f, n)))) names.push(n);
  if (!names.length) return no('folder.none');
  if (names.length > MANY) return no('folder.many', names.length);
  names.sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
  const all = await Promise.all(names.map((n) => f.file(n)));
  return (await openEach(all.flatMap((x) => (x ? [x] : [])))).join('\n') || null;
}

/** The folder of a test run asked for, and opened. */
export async function pickRun() {
  const f = await pickFolder();
  if (f) await openFiles([f]);
}

async function openRunIn(f: Folder, run_json: string): Promise<string | null> {
  const tab = await tabToOpenIn();
  const o = await cmdOf(tab, { OpenRunText: { dir: f.name, run_json } });
  if (!o.ok) {
    sayNotOpened(o.error ?? null, tab);
    return o.error ?? null;
  }
  if (f.handle) void lately(f.handle);
  const captures: string[] = (await tabStateNow(tab))?.run?.captures ?? [];
  let judged: [number, number] = [0, 0];
  let worker: Worker | null = null;
  let stopped: (r: null) => void = () => {};
  const run: Run = {
    dir: f.name,
    captures,
    async read(k) {
      const at = await f.file(captures[k]);
      if (!at) return { error: t('file.missing') };
      const file = await asFile(at);
      return { bytes: await file.arrayBuffer(), origin: openedAt(at, file) ?? '' };
    },
    stop() {
      worker?.terminate();
      stopped(null);
    },
  };
  await hold(tab, run, captures.length ? 0 : null, async (tell) => {
    const files = new Map<string, File>();
    for (const name of new Set(['run.json', ...captures])) {
      const at = await f.file(name);
      if (at) files.set(name, await asFile(at));
    }
    const tables = await requestTab<string>(tab, { t: 'protocol_tables' });
    const w = sendWasm(new Worker(new URL('./verify.worker.ts', import.meta.url), { type: 'module' }), await pageWasm);
    worker = w;
    const report = new Promise<Report | null>((ok) => {
      stopped = ok;
      w.onerror = (e) => ok({ error: e.message });
      w.onmessage = (e: MessageEvent<{ phase: string; done: number; total: number } | { report: Report }>) => {
        const m = e.data;
        if ('report' in m) return ok(m.report);
        const part = m.total ? m.done / m.total : 1;
        judged = m.phase === 'judge' ? [m.done, m.total] : judged;
        const at = m.phase === 'judge' ? JUDGED * part : JUDGED + (1 - JUDGED) * part;
        if (!tell({ dir: f.name, progress: at, judged })) run.stop();
      };
    });
    w.postMessage({ dir: f.name, files, tables });
    return report.finally(() => w.terminate());
  });
  return null;
}
