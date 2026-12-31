// Files in and out without paths: a recording chosen (the file picker), dropped on the window or fetched by URL
// (`?file=`) goes to the core as bytes (`Document::from_bytes`); an export comes back as a download (a list as CSV
// or JSON, the selected range as a .wireskein, a view as PNG). A recording whose place is known (`places.ts`) is saved
// back to its file. A test run: runs.ts.

import { createSignal } from 'solid-js';
import { activeKey, cmd, cmdOf, inTurn, markerFile, laidOf, newTab, openBeside, openBytes, openReference, rangeBytes, sayNotOpened, setsOf, tabRangeBytes, setLastError, setNotice, st, t, tabStateNow, tabToOpenIn, together } from './core';
import { askPlace, asFile, droppedOf, type Folder, folderAt, type Found, isFolder, keepHandle, pickHandles, placeOf, stampOf } from './places';
import { lately, recentPlace } from './recent';
import { openFolder } from './runs';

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

/** A file of the user's opened in a tab of its own, with its place when the browser gave it (a save goes back there);
 * one the browser cannot read (a folder dropped, a file gone since) is said so there. Gives why it did not open, or
 * null. `at`: the tab it opens in, when that was looked for already. */
export async function openFile(from: Found, at?: number): Promise<string | null> {
  try {
    const f = await asFile(from);
    const bytes = await f.arrayBuffer();
    const o = await openBytes(f.name, bytes, 0, openedAt(from, f), at);
    if (o.ok && !(from instanceof File)) void lately(from);
    return o.ok ? null : (o.error ?? null);
  } catch (e) {
    const tab = at ?? (await tabToOpenIn());
    const gone = !(from instanceof File) && (e as DOMException)?.name === 'NotFoundError';
    const why = t('file.unread').replace('{name}', from.name).replace('{why}', t(gone ? 'file.missing' : 'file.no_bytes'));
    sayNotOpened(why, tab);
    return why;
  }
}

/** The key of the place a file was opened from (kept with the recording: a save goes back there), its stamp as read
 * noted; undefined when the browser gave no place. */
export function openedAt(from: Found, f: File): string | undefined {
  if (from instanceof File) return undefined;
  const key = keepHandle(from);
  stamps.set(key, stampOf(f));
  return key;
}

/** A recording as text that is no file of the user's (what `joined` made): it has no place to be saved back to. */
async function openText(name: string, text: string): Promise<string | null> {
  const o = await openBytes(name, new TextEncoder().encode(text).buffer as ArrayBuffer);
  return o.ok ? null : (o.error ?? null);
}

/** The files to open, those of one shot that are a channel each (an oscilloscope's files, Logic 2's export) made one:
 * a bus on two of them cannot be read apart. */
async function joined(files: (Found | Folder)[]): Promise<(Found | Folder | { name: string; made: string })[]> {
  const csv = files.filter((f): f is Found => !isFolder(f) && /\.(csv|isf|trc|bin)$/i.test(f.name));
  if (csv.length < 2) return files;
  try {
    const all = await Promise.all(csv.map(async (f) => (await asFile(f)).arrayBuffer()));
    const groups = await together(csv.map((f) => f.name), await new Blob(all).arrayBuffer(), all.map((b) => b.byteLength));
    return files.flatMap((f): (Found | Folder | { name: string; made: string })[] => {
      const g = groups.find((g) => g.text !== undefined && g.files.some((i) => csv[i] === f));
      if (!g) return [f];
      return csv[Math.min(...g.files)] === f ? [{ name: g.name ?? f.name, made: g.text ?? '' }] : [];
    });
  } catch {
    return files; // (one that cannot be read is said so as it is opened)
  }
}

/** One of the files to open: as it is, made of several, or with those captured with it (`under`). */
type ToOpen = Found | Folder | { name: string; made: string } | { first: Found; under: Found[] };

/** Those captured at the same time (each holds its alignment to the first of them) made one. */
async function capturedTogether(files: ToOpen[]): Promise<ToOpen[]> {
  const ours = files.filter((f): f is Found => !('made' in f) && !('first' in f) && !isFolder(f) && /\.wireskein$/i.test(f.name));
  if (ours.length < 2) return files;
  try {
    const laid: unknown[] = [];
    // (one after another: each one's bytes are let go before the next's are read)
    for (const f of ours) laid.push(await laidOf(f.name, await (await asFile(f)).arrayBuffer()));
    const sets = (await setsOf(laid)).filter((s) => s.length > 1).map((s) => s.map((i) => ours[i]));
    return files.flatMap((f): ToOpen[] => {
      const set = sets.find((s) => s.some((x) => x === f));
      if (!set) return [f];
      return files.find((x) => set.some((y) => y === x)) === f ? [{ first: set[0], under: set.slice(1) }] : [];
    });
  } catch {
    return files; // (one that cannot be read is said so as it is opened)
  }
}

/** Recordings captured together opened in one tab, the others of them under the first; why one of them did not. */
async function openSet(first: Found, under: Found[]): Promise<string | null> {
  const tab = await tabToOpenIn();
  const w = await openFile(first, tab);
  if (w) return w;
  const why: string[] = [];
  for (const f of under) {
    try {
      const file = await asFile(f);
      const o = await openBeside(tab, f.name, await file.arrayBuffer(), openedAt(f, file));
      if (!o.ok) why.push(o.error ?? f.name);
    } catch {
      why.push(t('file.unread').replace('{name}', f.name).replace('{why}', t('file.no_bytes')));
    }
  }
  return why.length ? why.join('\n') : null;
}

/** Files opened one after another, each in a tab of its own (a folder: `openFolder`). Those that did not open are
 * said together at the end: one that opens after them, in the tab they left empty, would hide why. */
export function openFiles(files: Iterable<Found | Folder>) {
  const all = [...files];
  // (after those still opening: two lots at once would each take the same empty tab)
  return inTurn(async () => {
    sayNotOpened(null);
    const why = await openEach(all);
    if (why.length) sayNotOpened(why.join('\n'));
  });
}

/** The same, telling why those that did not open did not. */
export async function openEach(files: (Found | Folder)[]): Promise<string[]> {
  const why: string[] = [];
  for (const f of await capturedTogether(await joined(files))) {
    const w = await ('first' in f
      ? openSet(f.first, f.under)
      : 'made' in f
        ? openText(f.name, f.made)
        : isFolder(f)
          ? openFolder(f)
          : openFile(f));
    if (w) why.push(w);
  }
  return why;
}

/** One of the recent files (or a run's folder) opened, once the user lets the page read it. */
export async function openRecent(id: number) {
  const h = await recentPlace(id);
  if (h) await openFiles([h.kind === 'directory' ? folderAt(h as FileSystemDirectoryHandle) : (h as FileSystemFileHandle)]);
}

export async function pickFile() {
  const chosen = await pickHandles();
  if (chosen !== undefined) return openFiles(chosen ?? []);
  const i = document.createElement('input');
  i.type = 'file';
  i.accept = '.wireskein,.sr,.vcd,.csv,.isf,.trc,.bin,application/zip';
  i.multiple = true;
  i.onchange = () => void openFiles(i.files ?? []);
  i.click();
}

/** A recording chosen to compare: opened beside the one open, aligned in time. */
export function pickReference() {
  const i = document.createElement('input');
  i.type = 'file';
  i.accept = '.wireskein,.sr,.vcd,.csv,.isf,.trc,.bin,application/zip';
  // (compared with the one it was asked for)
  const tab = activeKey();
  i.onchange = async () => {
    const f = i.files?.[0];
    if (f) openReference(f.name, await f.arrayBuffer(), tab);
  };
  i.click();
}

/** The path of a URL on this page's server (where a save goes back), or undefined for another server's. */
export function originOf(url: string): string | undefined {
  const u = new URL(url, location.href);
  return u.origin === location.origin ? u.pathname : undefined;
}

/** The file name at the end of a URL (as it is written there when it is no percent-encoding: `50%.sr`). */
export function nameOf(url: string): string {
  const last = new URL(url, location.href).pathname.split('/').pop() || 'recording';
  try {
    return decodeURIComponent(last);
  } catch {
    return last;
  }
}

/** What tells each recording's file as it was read from as it is now, by the recording's place (`Document::origin`;
 * `Place::stamp`): checked when it is saved there, so that a file another tool changed since is not written over (the
 * core asks, `Reason::Changed`); a save written there gives the next one. */
const stamps = new Map<string, string>();

/** The ETag of a recording fetched from this page's server kept for its save. */
export function keepEtag(url: string, r: Response) {
  const o = originOf(url);
  const tag = r.headers.get('ETag');
  if (o && tag) stamps.set(o, tag);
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
  const at = inPlace ? activeKey() : undefined;
  const r = await fetched(url);
  if (!r) return;
  keepEtag(url, r);
  return openBytes(nameOf(url), await r.arrayBuffer(), part, originOf(url), at);
}

/** A recording fetched from a URL opened as the reference beside the one open (`?ref=`, the list's compare). */
export async function openReferenceUrl(url: string) {
  const tab = activeKey();
  const r = await fetched(url, setLastError);
  if (!r) return;
  return openReference(nameOf(url), await r.arrayBuffer(), tab);
}

/** A question about what is unsaved being answered: what it saves is a download when it has no place, not asked about
 * (the recording goes with the answer: a place not given would lose it). */
let answering = false;
export async function answerUnsaved(a: unknown) {
  answering = true;
  try {
    return await cmd({ Unsaved: a });
  } finally {
    answering = false;
  }
}

/** A recording saved for the first time (a capture, a file without its place, another format's made a WireSkein
 * one): the user asked where, and the next saves go back there. False when there is no asking here: a download.
 * `tab`: the one it is of (the place is told to it, not to the one brought to the front while it was asked). */
async function saveFirst(f: { name: string; bytes: ArrayBuffer }, tab: number): Promise<boolean> {
  const d = (await tabStateNow(tab))?.doc;
  // (a copy of a recording that has its place is a download, as its button says)
  if (!d || d.origin || d.title !== f.name) return false;
  const h = await askPlace(f.name);
  if (h === undefined) return false;
  if (h === null) {
    await cmdOf(tab, { SavedTo: { origin: null } });
    return true;
  }
  const key = keepHandle(h);
  const w = await placeOf(key)!.write(f.bytes, null);
  if (w === 'changed' || 'error' in w) {
    setLastError(`${t('web.save_failed')}: ${w === 'changed' ? h.name : w.error}`);
    return false;
  }
  if (w.stamp) stamps.set(key, w.stamp);
  await cmdOf(tab, { SavedTo: { origin: key, name: h.name } });
  void lately(h);
  setNotice(`${t('web.saved')} ${h.name}`);
  return true;
}

interface Kept {
  name: string;
  mime: string;
  bytes: ArrayBuffer;
  origin: string | null;
  overwrite?: boolean;
}

/** A file the core gave back to keep (a recording with its markers, notes and layout written in): written back to
 * the file it came from when its place is known (`places.ts`: served by `wireskein gui`, or a file of the user's
 * chosen or dropped where the browser gives its place); at its first save, to where the user says (`saveFirst`);
 * otherwise, or when that fails, a download (what was saved is never lost). Only while the file is as it was read:
 * when another tool changed it since, nothing is written and the core asks (`SaveRefused`: overwrite anyway / a
 * download / cancel). `tab`: the one it is of. */
export async function keepFile(f: Kept, tab: number) {
  const place = placeOf(f.origin);
  if (place && f.origin) {
    const origin = f.origin;
    const w = await place.write(f.bytes, f.overwrite ? null : (stamps.get(origin) ?? null)).catch((e) => ({ error: String(e) }));
    if (w === 'changed') {
      // changed since it was read: nothing written; the core asks what to do
      const o = await cmdOf(tab, { SaveRefused: { origin } }).catch((e): { ok: boolean; error?: string } => ({ ok: false, error: String(e) }));
      if (o.ok) return;
      // the recording from there is no longer open (or another question waits): kept as a download
      setLastError(`${t('web.save_failed')}: ${o.error ?? place.name}`);
    } else if ('error' in w) {
      setLastError(`${t('web.save_failed')}: ${w.error}`);
    } else {
      if (w.stamp) stamps.set(origin, w.stamp);
      setLastError(null);
      setNotice(`${t('web.saved')} ${place.name}`);
      return;
    }
  } else if (!f.origin && !answering && (await saveFirst(f, tab).catch(() => false))) {
    return;
  }
  download(f.name, f.bytes, f.mime);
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
    if (!e.dataTransfer?.files.length) return;
    e.preventDefault();
    void droppedOf(e.dataTransfer).then(openFiles);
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
  const { key } = await newTab();
  await openBytes(r.name ?? 'range.wireskein', r.bytes, 0, undefined, key);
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

/** The file of the recording in front changed since it was read (its stamp not the one kept), and the recording was
 * not kept over the change: the bar that offers to read it again. */
export const [diskChanged, setDiskChanged] = createSignal(false);
/** By place: the stamp the user kept the recording open over (`keepOpen`), the one last read again by itself (each
 * change read once: a question cancelled leaves the bar until the next change), and the last seen. */
const keptOver = new Map<string, string>();
const triedTag = new Map<string, string>();
const seenTag = new Map<string, string>();
const AUTO_KEY = 'wireskein.autoReload';

/** Whether the recording is read again by itself when its file changes (kept in this browser). */
export function autoReloadKept() {
  try {
    return localStorage.getItem(AUTO_KEY) === '1';
  } catch {
    return false; // no storage here
  }
}
/** Read again by itself or not: kept in this browser, and the tab in front's core told. */
export async function setAutoReload(on: boolean) {
  try {
    if (on) localStorage.setItem(AUTO_KEY, '1');
    else localStorage.removeItem(AUTO_KEY);
  } catch {
    // no storage here: for while the page is open
  }
  await cmd({ SetAutoReload: on });
}

/** A read again waiting on the question about what is unsaved: its stamp becomes the recording's once the tab holds
 * another opening (`generation`), and is dropped when the question went with the recording kept. */
let reading: { origin: string; tag: string | null; generation: number } | null = null;

/** The recording in front read again from its place, in its tab (what is unsaved asked about first). Its stamp is
 * kept only once it is open: a question cancelled leaves the file told as changed. */
export async function reloadFront() {
  const tab = activeKey();
  const d = st()?.doc;
  const place = placeOf(d?.origin);
  if (!place) return;
  const r = await place.read();
  if ('error' in r) return setLastError(r.error);
  // (the user went to another tab while it was read: told again when this one is in front)
  if (activeKey() !== tab) return;
  reading = { origin: d.origin, tag: r.stamp, generation: d.generation };
  // (settled at the next look: the tab's state comes with a frame)
  await openBytes(place.name, r.bytes, d.part ?? 0, d.origin, tab);
}

/** The read again waiting: its stamp kept once the recording was read again, let go once the question went. */
function settleReading() {
  const s = st();
  if (!reading || s?.confirm) return;
  if (s?.doc?.origin === reading.origin && s.doc.generation !== reading.generation) {
    if (reading.tag) stamps.set(reading.origin, reading.tag);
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

/** The file of the recording in front looked at in its place about every 2 s (`Place::stamp`; the desktop app's
 * `Session::watch_disk`): told, or with *read again when it changes* read again at once, once a change. */
export function watchFile() {
  const look = async () => {
    settleReading();
    if (reading) return;
    const o: string | undefined = st()?.doc?.origin ?? undefined;
    const place = placeOf(o);
    if (!place || !o || !stamps.get(o)) {
      setDiskChanged(false);
      return;
    }
    const tag = await place.stamp().catch(() => null);
    if (!tag) return;
    seenTag.set(o, tag);
    const changed = tag !== stamps.get(o) && keptOver.get(o) !== tag;
    if (changed && st()?.auto_reload && !st()?.confirm && triedTag.get(o) !== tag) {
      triedTag.set(o, tag);
      await reloadFront();
      return;
    }
    setDiskChanged(changed);
  };
  setInterval(look, 2000);
}
