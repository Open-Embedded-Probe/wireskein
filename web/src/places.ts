// Where a recording's file is, when the page can write it there: on the server of `wireskein gui` (its URL), or on the
// user's own disk, chosen or dropped here (the File System Access API: Chrome and Edge on a computer; elsewhere a
// file comes without its place, and a save is a download). The core keeps the place's key with the recording
// (`Document::origin`) and gives it back with the file to keep (`Outcome::File`).

import { served } from './core';

/** What came of a write: the file's stamp now; 'changed': nothing written, another tool changed it since `stamp`; or
 * why it could not be. */
export type Written = { stamp: string | null } | 'changed' | { error: string };

export interface Place {
  name: string;
  /** The file read again, with its stamp. */
  read(): Promise<{ bytes: ArrayBuffer; stamp: string | null } | { error: string }>;
  /** What tells the file as it is now from as it was (null: gone, or not known now). */
  stamp(): Promise<string | null>;
  /** Written, all of it or nothing; only when the file is as `stamp` says (null: whatever is there). */
  write(bytes: ArrayBuffer, stamp: string | null): Promise<Written>;
}

// ------------------------------------------------------------------------------------------------ on the server

/** A file below `wireskein gui`'s directory: its ETag is its stamp, sent back as `If-Match`. */
function onServer(url: string): Place {
  const at = (init: RequestInit) => fetch(url, { cache: 'no-store', credentials: 'same-origin', ...init });
  return {
    name: decodeURIComponent(url.split('/').pop() || 'recording'),
    async read() {
      const r = await at({});
      if (!r.ok) return { error: `${url}: ${r.status}` };
      return { bytes: await r.arrayBuffer(), stamp: r.headers.get('ETag') };
    },
    stamp: async () => (await at({ method: 'HEAD' })).headers.get('ETag'),
    async write(bytes, stamp) {
      const r = await fetch('/api/file?path=' + encodeURIComponent(url), {
        method: 'PUT',
        headers: { 'Content-Type': 'application/octet-stream', 'If-Match': stamp ?? '*' },
        body: bytes,
        credentials: 'same-origin',
      });
      if (r.status === 412) return 'changed';
      if (!r.ok) return { error: `${r.status} ${(await r.text()).trim()}` };
      const j = await r.json();
      return { stamp: r.headers.get('ETag') ?? j.etag ?? null };
    },
  };
}

// ------------------------------------------------------------------------------------------------ on the user's disk

interface Handle extends FileSystemFileHandle {
  requestPermission?(o: { mode: 'read' | 'readwrite' }): Promise<PermissionState>;
}
type Picker = (o: object) => Promise<Handle[]>;

/** The files on the user's disk whose place is known, by key: each opening its own (a file open in two tabs: what
 * one saves is a change to the other). */
const handles = new Map<string, Handle>();
const KEY = 'file:';
let opened = 0;

/** A recording's key for the file it was opened from, kept while the page is open. */
export function keepHandle(h: FileSystemFileHandle): string {
  const key = `${KEY}${++opened}/${h.name}`;
  handles.set(key, h as Handle);
  return key;
}
/** Whether the key is of a file on the user's disk (known in this page alone: no URL). */
export const onDisk = (key: string | null | undefined) => !!key?.startsWith(KEY);

export const stampOf = (f: File) => `${f.lastModified}-${f.size}`;

function inHandle(h: Handle): Place {
  const now = async () => stampOf(await h.getFile());
  return {
    name: h.name,
    async read() {
      try {
        const f = await h.getFile();
        return { bytes: await f.arrayBuffer(), stamp: stampOf(f) };
      } catch (e) {
        return { error: `${h.name}: ${e}` };
      }
    },
    stamp: () => now().catch(() => null),
    async write(bytes, stamp) {
      try {
        // (the browser asks the user once for each file)
        const may = (await h.requestPermission?.({ mode: 'readwrite' })) ?? 'granted';
        if (may !== 'granted') return { error: h.name };
        if (stamp !== null && (await now().catch(() => null)) !== stamp) return 'changed';
        // (written beside it and put in its place when closed: all of it or nothing)
        const w = await h.createWritable();
        await w.write(bytes);
        await w.close();
        return { stamp: await now() };
      } catch (e) {
        return { error: String(e) };
      }
    },
  };
}

const TYPES = [{ accept: { 'application/octet-stream': ['.wireskein', '.sr', '.vcd', '.csv'] } }];

/** The browser's own dialog that gives files with their places: those chosen, null when it was closed, undefined
 * where there is none (or it may not be opened here: a page inside another). */
export async function pickHandles(): Promise<FileSystemFileHandle[] | null | undefined> {
  const pick = (window as { showOpenFilePicker?: Picker }).showOpenFilePicker;
  if (!pick) return undefined;
  try {
    return await pick.call(window, { id: 'recording', multiple: true, types: TYPES });
  } catch (e) {
    return (e as DOMException)?.name === 'AbortError' ? null : undefined;
  }
}

/** The browser's dialog that asks where a new file goes: its place, null when it was closed without one, undefined
 * where there is no such dialog (or it may not open now: too long after the press). */
export async function askPlace(name: string): Promise<FileSystemFileHandle | null | undefined> {
  const ask = (window as { showSaveFilePicker?: (o: object) => Promise<Handle> }).showSaveFilePicker;
  if (!ask) return undefined;
  const types = [{ description: 'WireSkein', accept: { 'application/octet-stream': ['.wireskein'] } }];
  try {
    return await ask.call(window, { id: 'recording', suggestedName: name, types });
  } catch (e) {
    return (e as DOMException)?.name === 'AbortError' ? null : undefined;
  }
}

/** What was dropped, with its places where the browser gives them. Asked for at once: what a drop holds is gone once
 * its event is over. */
export async function droppedOf(d: DataTransfer): Promise<(File | FileSystemFileHandle)[]> {
  type Item = DataTransferItem & { getAsFileSystemHandle?(): Promise<FileSystemHandle | null> };
  const items = [...d.items].filter((i) => i.kind === 'file') as Item[];
  const each = items.map((i) => [i.getAsFile(), i.getAsFileSystemHandle?.().catch(() => null)] as const);
  const all = await Promise.all(each.map(async ([f, h]) => ((await h)?.kind === 'file' ? ((await h) as FileSystemFileHandle) : f)));
  return all.filter((x) => x !== null);
}

/** Where the recording of that key is, when a save can go back there. */
export function placeOf(key: string | null | undefined): Place | null {
  if (!key) return null;
  if (key.startsWith('/files/')) return served()?.save ? onServer(key) : null;
  const h = handles.get(key);
  return h ? inHandle(h) : null;
}
