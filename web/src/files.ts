// Files in and out without paths: a recording chosen (the file picker), dropped on the window or fetched by URL
// (`?file=`) goes to the core as bytes (`Document::from_bytes`); an export comes back as a download (a list as CSV
// or JSON, the selected range as a .wireskein, a view as PNG). Served by `wireskein gui`, a recording fetched from
// it is saved back to its file (`PUT /api/file`) and a run is given by the server (`?run=`: run.json's captures,
// then its verification).

import { createSignal } from 'solid-js';
import { cmd, markerFile, newTab, openBytes, openReference, openRunCaptureBytes, rangeBytes, sayNotOpened, served, tabRangeBytes, setLastError, setNotice, st, t, tabToOpenIn } from './core';

export function download(name: string, data: BlobPart, mime: string) {
  const url = URL.createObjectURL(new Blob([data], { type: mime }));
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
}

/** A file of the user's opened in a tab of its own; one the browser cannot read (a folder dropped, a file gone since)
 * is said so there. Gives why it did not open, or null. */
export async function openFile(f: File): Promise<string | null> {
  const bytes = await f.arrayBuffer().catch(() => null);
  if (bytes) {
    const o = await openBytes(f.name, bytes);
    return o.ok ? null : (o.error ?? null);
  }
  await tabToOpenIn();
  const why = t('file.unread').replace('{name}', f.name).replace('{why}', t('file.no_bytes'));
  sayNotOpened(why);
  return why;
}

/** Files opened one after another, each in a tab of its own. Those that did not open are said together at the end:
 * one that opens after them, in the tab they left empty, would hide why. */
export async function openFiles(files: Iterable<File>) {
  const why: string[] = [];
  for (const f of [...files]) {
    const w = await openFile(f);
    if (w) why.push(w);
  }
  if (why.length) sayNotOpened(why.join('\n'));
}

export function pickFile() {
  const i = document.createElement('input');
  i.type = 'file';
  i.accept = '.wireskein,.sr,.vcd,.csv,application/zip';
  i.multiple = true;
  i.onchange = () => void openFiles(i.files ?? []);
  i.click();
}

/** A recording chosen to compare: opened beside the one open, aligned in time. */
export function pickReference() {
  const i = document.createElement('input');
  i.type = 'file';
  i.accept = '.wireskein,.sr,.vcd,.csv,application/zip';
  i.onchange = async () => {
    const f = i.files?.[0];
    if (f) openReference(f.name, await f.arrayBuffer());
  };
  i.click();
}

/** The path of a URL on this page's server (where a save goes back), or undefined for another server's. */
export function originOf(url: string): string | undefined {
  const u = new URL(url, location.href);
  return u.origin === location.origin ? u.pathname : undefined;
}

const nameOf = (url: string) => decodeURIComponent(new URL(url, location.href).pathname.split('/').pop() || 'recording');

/** The ETag each recording came with (by its origin, `Document::origin`: `wireskein gui` gives one with a
 * recording), sent back as `If-Match` when it is saved there, so that a file another tool changed since is not
 * written over (412: the core asks, `Reason::Changed`); a save written there gives the next one. */
const etags = new Map<string, string>();

/** The ETag of a recording fetched from this page's server kept for its save. */
export function keepEtag(url: string, r: Response) {
  const o = originOf(url);
  const tag = r.headers.get('ETag');
  if (o && tag) etags.set(o, tag);
}

/** What a URL gives, or null with the reason said (`tell`: where): a page that is not there is no recording (its own
 * text would be read as one). */
export async function fetched(url: string, tell: (why: string) => void = sayNotOpened): Promise<Response | null> {
  const say = (key: string, status = '') => {
    const host = new URL(url, location.href).host;
    tell(t(key).replace('{name}', nameOf(url)).replace('{host}', host).replace('{status}', status));
    return null;
  };
  let r: Response;
  try {
    r = await fetch(url);
  } catch {
    return say('file.no_answer');
  }
  if (r.ok) return r;
  return say(r.status === 404 ? 'file.not_there' : 'file.refused', String(r.status));
}

/** A recording fetched from a URL, opened in a tab of its own (`inPlace`: in the one in front, through its
 * question about what is unsaved). */
export async function openUrl(url: string, part = 0, inPlace = false) {
  const r = await fetched(url);
  if (!r) return;
  keepEtag(url, r);
  return openBytes(nameOf(url), await r.arrayBuffer(), part, originOf(url), inPlace);
}

/** A recording fetched from a URL opened as the reference beside the one open (`?ref=`, the list's compare). */
export async function openReferenceUrl(url: string) {
  const r = await fetched(url, setLastError);
  if (!r) return;
  return openReference(nameOf(url), await r.arrayBuffer());
}

/** A file the core gave back to keep (a recording with its markers, notes and layout written in): written back to
 * the file it came from when the app is served by `wireskein gui` (`PUT /api/file`: atomically, on the server);
 * otherwise, or when that fails, a download (what was saved is never lost). Only while the file is as it was
 * fetched (`If-Match`, its ETag): when another tool changed it since, the server writes nothing (412) and the core
 * asks (`SaveRefused`: overwrite anyway, `If-Match: *` / a download / cancel). */
export async function keepFile(f: {
  name: string;
  mime: string;
  bytes: ArrayBuffer;
  origin: string | null;
  overwrite?: boolean;
}) {
  if (served()?.save && f.origin?.startsWith('/files/')) {
    const origin = f.origin;
    try {
      const headers: Record<string, string> = { 'Content-Type': 'application/octet-stream' };
      const tag = f.overwrite ? '*' : etags.get(origin);
      if (tag) headers['If-Match'] = tag;
      const r = await fetch('/api/file?path=' + encodeURIComponent(origin), {
        method: 'PUT',
        headers,
        body: f.bytes,
        credentials: 'same-origin',
      });
      if (r.ok) {
        const j = await r.json();
        const now = r.headers.get('ETag') ?? j.etag;
        if (now) etags.set(origin, now);
        setLastError(null);
        setNotice(`${t('web.saved')} ${j.saved}`);
        return;
      }
      if (r.status === 412) {
        // changed on the server's disk since it was fetched: nothing written; the core asks what to do
        const o = await cmd({ SaveRefused: { origin } });
        if (o.ok) return;
        // the recording from there is no longer open (or another question waits): kept as a download
        setLastError(`${t('web.save_failed')}: ${o.error ?? r.status}`);
        download(f.name, f.bytes, f.mime);
        return;
      }
      setLastError(`${t('web.save_failed')}: ${r.status} ${(await r.text()).trim()}`);
    } catch (e) {
      setLastError(`${t('web.save_failed')}: ${e}`);
    }
  }
  download(f.name, f.bytes, f.mime);
}

// ------------------------------------------------------------------------------------------------ a test run

/** The run open (served by `wireskein gui`): its captures' URLs. */
let run: { dir: string; captures: string[]; urls: (string | null)[] } | null = null;

/** How far the server's verification of a run is (`/api/run/report?job=`): its directory as the core names it, 0 to
 * 1 (0.75 once its expected sections are judged, as the desktop app's), the expected sections judged and in all. */
export interface RunProgress {
  dir: string;
  progress: number;
  judged: [number, number];
}
export const [runProgress, setRunProgress] = createSignal<RunProgress | null>(null);
/** The last progress a verification gave (kept once it is done: drivers read it, tools/smoke.mjs). */
export let runProgressLast: RunProgress | null = null;
/** The verification being polled (a run opened since stops the one before). */
let reportJob: string | null = null;

/** The run's report: made in the background and polled for its progress where the server can (API 4), else asked
 * for at once (it answers when it is done). */
async function runReport(dir: string, q: string): Promise<any> {
  if ((served()?.api ?? 0) < 4) {
    const x = await fetch('/api/run/report' + q);
    return x.ok ? x.json() : { error: `${x.status}` };
  }
  const before = reportJob;
  if (before) fetch('/api/run/report?job=' + before + '&cancel=1').catch(() => {});
  const s = await fetch('/api/run/report' + q + '&progress=1');
  if (!s.ok) return { error: `${s.status}` };
  const job = (await s.json()).job as string;
  reportJob = job;
  setRunProgress({ dir, progress: 0, judged: [0, 0] });
  for (;;) {
    const x = await fetch('/api/run/report?job=' + job);
    if (!x.ok) return { error: `${x.status}` };
    const st = await x.json();
    if (reportJob === job) {
      runProgressLast = { dir, progress: st.progress, judged: st.judged };
      setRunProgress(runProgressLast);
    }
    if (st.finished) {
      // another run opened since: its report is not this one's to give
      const mine = reportJob === job;
      if (mine) {
        reportJob = null;
        setRunProgress(null);
      }
      return mine ? st : null;
    }
    await new Promise((r) => setTimeout(r, 250));
  }
}

/** A run served by `wireskein gui` (`?run=DIR`): run.json's captures at once and the first opened; the verification
 * the server makes (the long part) given to the core when it comes, as the desktop app verifies in the background. */
export async function openRun(dir: string) {
  if (!served()?.runs) {
    setLastError(t('web.run_native'));
    return;
  }
  const q = '?dir=' + encodeURIComponent(dir);
  // a run opens in a tab of its own too (the one in front when it holds nothing)
  await tabToOpenIn();
  const r = await fetch('/api/run' + q);
  const j = r.ok || r.status === 422 ? await r.json().catch(() => null) : null;
  if (!j || j.error) {
    setLastError(`${dir}: ${j?.error ?? r.status}`);
    return;
  }
  const o = await cmd({ OpenRunGiven: { dir: j.dir, captures: j.captures } });
  if (!o.ok) return;
  run = { dir: j.dir, captures: j.captures, urls: j.urls };
  if (j.first !== null) await openRunCapture(j.first);
  runReport(j.dir, q)
    .catch((e) => ({ error: String(e) }))
    .then((rep) =>
      rep &&
      cmd({
        RunVerified: {
          dir: j.dir,
          report: { results: rep.results ?? [], summary: rep.summary ?? {} },
          sections: rep.sections ?? [],
          error: rep.error ?? null,
        },
      }),
    );
}

/** Capture `k` of the run open (its part numbered `part` in the file; the first when not given). */
export async function openRunCapture(k: number, part = -1) {
  const url = run?.urls[k];
  if (!run || !url) {
    setLastError(t('web.run_native'));
    return;
  }
  const r = await fetch(url);
  if (!r.ok) {
    setLastError(`${run.captures[k]}: ${r.status}`);
    return;
  }
  keepEtag(url, r);
  return openRunCaptureBytes(k, run.captures[k], await r.arrayBuffer(), part, originOf(url) ?? '');
}

/** Files dropped anywhere on the window are opened, each in a tab of its own. */
export function acceptDrops(onOver: (on: boolean) => void) {
  window.addEventListener('dragover', (e) => {
    if (e.dataTransfer?.types.includes('Files')) {
      e.preventDefault();
      onOver(true);
    }
  });
  window.addEventListener('dragleave', (e) => {
    if (!e.relatedTarget) onOver(false);
  });
  window.addEventListener('drop', (e) => {
    onOver(false);
    const files = e.dataTransfer?.files;
    if (!files?.length) return;
    e.preventDefault();
    void openFiles(files);
  });
}

/** A new capture id from the browser's randomness. */
const newId = () => Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) => b.toString(16).padStart(2, '0')).join('');

/** The range the core was asked to open in a tab of its own (`UiAction::OpenRangeTab`): its bytes taken from the tab
 * in front and opened in a new one beside it (a tab is a core of its own). The tab it came from is as it was. */
export async function openRangeTab() {
  const r = await tabRangeBytes(newId());
  if (!r.ok || !r.bytes) {
    if (r.error) setLastError(r.error);
    return;
  }
  await newTab();
  await openBytes(r.name ?? 'range.wireskein', r.bytes, 0, undefined, true);
}

/** A file per marker (`UiAction::ExportByMarkers`): each marker's stretch a .wireskein download of its own (the
 * desktop app writes them into a folder; a page has no folder to write to). */
export async function exportByMarkers() {
  const n = (await markerFile(-1, '')).n ?? 0;
  if (!n) return setLastError(t('msg.no_marker_ranges'));
  for (let i = 0; i < n; i++) {
    const r = await markerFile(i, newId());
    if (!r.ok || !r.bytes) return setLastError(r.error ?? t('msg.no_marker_ranges'));
    download(r.name ?? `marker-${i + 1}.wireskein`, r.bytes, 'application/zip');
  }
  setNotice(t('msg.marker_files').replace('{n}', String(n)));
}

/** The selected range as a .wireskein download (a new capture id from the browser's randomness). */
export async function exportRange() {
  const id = newId();
  const r = await rangeBytes(id);
  if (r.ok && r.bytes) download(r.name ?? 'range.wireskein', r.bytes, 'application/zip');
  else setLastError(r.error ?? t('msg.no_range'));
}

// ------------------------------------------------------------------------------------------------ the file changed

/** The recording in front changed on the server's disk since it was fetched (its ETag not the one kept), and was
 * not kept over the change: the bar that offers to read it again. */
export const [diskChanged, setDiskChanged] = createSignal(false);
/** By origin: the ETag the user kept the recording open over (`keepOpen`), the one last read again by itself (each
 * change read once: a question cancelled leaves the bar until the next change), and the last seen. */
const keptOver = new Map<string, string>();
const triedTag = new Map<string, string>();
const seenTag = new Map<string, string>();
const AUTO_KEY = 'wireskein.autoReload';

/** Whether the recording is read again by itself when its file changes (kept in this browser). */
export const autoReloadKept = () => localStorage.getItem(AUTO_KEY) === '1';
/** Read again by itself or not: kept in this browser, and the tab in front's core told. */
export async function setAutoReload(on: boolean) {
  if (on) localStorage.setItem(AUTO_KEY, '1');
  else localStorage.removeItem(AUTO_KEY);
  await cmd({ SetAutoReload: on });
}

/** A read again waiting on the question about what is unsaved: its ETag becomes the recording's once the tab holds
 * another opening (`generation`), and is dropped when the question went with the recording kept. */
let reading: { origin: string; tag: string | null; generation: number } | null = null;

/** The recording in front read again from the server, in its tab (what is unsaved asked about first). Its ETag is
 * kept only once it is open: a question cancelled leaves the file told as changed. */
export async function reloadFront() {
  const d = st()?.doc;
  if (!d?.origin) return;
  const r = await fetch(d.origin, { cache: 'no-store' });
  if (!r.ok) {
    setLastError(`${d.origin}: ${r.status}`);
    return;
  }
  reading = { origin: d.origin, tag: r.headers.get('ETag'), generation: d.generation };
  // (settled at the next look: the tab's state comes with a frame)
  await openBytes(nameOf(d.origin), await r.arrayBuffer(), d.part ?? 0, d.origin, true);
}

/** The read again waiting: its ETag kept once the recording was read again, let go once the question went. */
function settleReading() {
  const s = st();
  if (!reading || s?.confirm) return;
  if (s?.doc?.origin === reading.origin && s.doc.generation !== reading.generation) {
    if (reading.tag) etags.set(reading.origin, reading.tag);
    setDiskChanged(false);
  }
  reading = null;
}

/** The recording in front kept open over the change (not told again until it changes again). */
export function keepOpen() {
  const o = st()?.doc?.origin;
  const tag = o ? seenTag.get(o) : undefined;
  if (o && tag) keptOver.set(o, tag);
  setDiskChanged(false);
}

/** The file of the recording in front looked at on the server about every 2 s (`HEAD`, its ETag; when served by
 * `wireskein gui`; the desktop app's `Session::watch_disk`): told, or with *read again when it changes* read again
 * at once, once a change. */
export function watchServer() {
  const look = async () => {
    settleReading();
    if (reading) return;
    const o: string | undefined = st()?.doc?.origin ?? undefined;
    if (!served()?.save || !o?.startsWith('/files/') || !etags.get(o)) {
      setDiskChanged(false);
      return;
    }
    let tag: string | null = null;
    try {
      tag = (await fetch(o, { method: 'HEAD', cache: 'no-store', credentials: 'same-origin' })).headers.get('ETag');
    } catch {
      return;
    }
    if (!tag) return;
    seenTag.set(o, tag);
    const changed = tag !== etags.get(o) && keptOver.get(o) !== tag;
    if (changed && st()?.auto_reload && !st()?.confirm && triedTag.get(o) !== tag) {
      triedTag.set(o, tag);
      await reloadFront();
      return;
    }
    setDiskChanged(changed);
  };
  setInterval(look, 2000);
}
