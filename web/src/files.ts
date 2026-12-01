// Files in and out without paths: a recording chosen (the file picker), dropped on the window or fetched by URL
// (`?file=`) goes to the core as bytes (`Document::from_bytes`); an export comes back as a download (a list as CSV
// or JSON, the selected range as a .wireskein, a view as PNG). Served by `wireskein gui`, a recording fetched from
// it is saved back to its file (`PUT /api/file`) and a run is given by the server (`?run=`: run.json's captures,
// then its verification).

import { cmd, openBytes, openReference, openRunCaptureBytes, rangeBytes, served, setLastError, setNotice, t } from './core';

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

export function savePng(c: HTMLCanvasElement, name: string) {
  c.toBlob((b) => b && download(name, b, 'image/png'), 'image/png');
}

export async function openFile(f: File) {
  const bytes = await f.arrayBuffer();
  return openBytes(f.name, bytes);
}

export function pickFile() {
  const i = document.createElement('input');
  i.type = 'file';
  i.accept = '.wireskein,.sr,.vcd,application/zip';
  i.onchange = () => {
    const f = i.files?.[0];
    if (f) openFile(f);
  };
  i.click();
}

/** A recording chosen to compare: opened beside the one open, aligned in time. */
export function pickReference() {
  const i = document.createElement('input');
  i.type = 'file';
  i.accept = '.wireskein,.sr,.vcd,application/zip';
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
function keepEtag(url: string, r: Response) {
  const o = originOf(url);
  const tag = r.headers.get('ETag');
  if (o && tag) etags.set(o, tag);
}

export async function openUrl(url: string, part = 0) {
  const r = await fetch(url);
  if (!r.ok) {
    setLastError(`${url}: ${r.status}`);
    return;
  }
  keepEtag(url, r);
  return openBytes(nameOf(url), await r.arrayBuffer(), part, originOf(url));
}

/** A recording fetched from a URL opened as the reference beside the one open (`?ref=`, the list's compare). */
export async function openReferenceUrl(url: string) {
  const r = await fetch(url);
  if (!r.ok) {
    setLastError(`${url}: ${r.status}`);
    return;
  }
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

/** A run served by `wireskein gui` (`?run=DIR`): run.json's captures at once and the first opened; the verification
 * the server makes (the long part) given to the core when it comes, as the desktop app verifies in the background. */
export async function openRun(dir: string) {
  if (!served()?.runs) {
    setLastError(t('web.run_native'));
    return;
  }
  const q = '?dir=' + encodeURIComponent(dir);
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
  fetch('/api/run/report' + q)
    .then((x) => (x.ok ? x.json() : { error: `${x.status}` }))
    .catch((e) => ({ error: String(e) }))
    .then((rep) =>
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

/** Files dropped anywhere on the window are opened (the first recording of them). */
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
    const f = e.dataTransfer?.files?.[0];
    if (!f) return;
    e.preventDefault();
    openFile(f);
  });
}

/** The selected range as a .wireskein download (a new capture id from the browser's randomness). */
export async function exportRange() {
  const id = Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) => b.toString(16).padStart(2, '0')).join('');
  const r = await rangeBytes(id);
  if (r.ok && r.bytes) download(r.name ?? 'range.wireskein', r.bytes, 'application/zip');
  else setLastError(r.error ?? t('msg.no_range'));
}
