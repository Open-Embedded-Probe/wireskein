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

const TYPES = [{ accept: { 'application/octet-stream': ['.wireskein', '.sr', '.vcd', '.csv', '.isf', '.trc', '.bin'] } }];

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
export async function droppedOf(d: DataTransfer): Promise<(Found | Folder)[]> {
  type Item = DataTransferItem & { getAsFileSystemHandle?(): Promise<FileSystemHandle | null> };
  const items = [...d.items].filter((i) => i.kind === 'file') as Item[];
  const each = items.map((i) => ({ file: i.getAsFile(), entry: i.webkitGetAsEntry?.(), place: i.getAsFileSystemHandle?.().catch(() => null) }));
  const all = await Promise.all(
    each.map(async ({ file, entry, place }) => {
      const h = await place;
      if (h?.kind === 'file') return h as FileSystemFileHandle;
      if (h) return folderAt(h as FileSystemDirectoryHandle);
      return entry?.isDirectory ? folderOfEntry(entry as FileSystemDirectoryEntry) : file;
    }),
  );
  return all.filter((x) => x !== null);
}

// ------------------------------------------------------------------------------------------------ a folder

/** A file as the browser gave it: with its place, or its content alone. */
export type Found = File | FileSystemFileHandle;
export const asFile = async (x: Found): Promise<File> => (x instanceof File ? x : x.getFile());

/** A folder of the user's, chosen or dropped, read as its files are asked for. */
export interface Folder {
  name: string;
  /** Its place, where the browser gives it (for the recent files). */
  handle?: FileSystemDirectoryHandle;
  /** The file at a path below it ('/' between its parts); null: none there. */
  file(path: string): Promise<Found | null>;
  /** The names of the files directly in it. */
  names(): Promise<string[]>;
}
export const isFolder = (x: Found | Folder): x is Folder => 'names' in x;

const partsOf = (path: string) => path.split('/').filter((p) => p && p !== '.');

export function folderAt(handle: FileSystemDirectoryHandle): Folder {
  return {
    name: handle.name,
    handle,
    async file(path) {
      const parts = partsOf(path);
      const last = parts.pop();
      try {
        let d = handle;
        for (const p of parts) d = await d.getDirectoryHandle(p);
        return last ? await d.getFileHandle(last) : null;
      } catch {
        return null;
      }
    },
    async names() {
      const out: string[] = [];
      const all = (handle as unknown as { values(): AsyncIterable<FileSystemHandle> }).values();
      for await (const x of all) if (x.kind === 'file') out.push(x.name);
      return out;
    },
  };
}

/** A folder dropped where the browser gives no places (Firefox, Safari). */
function folderOfEntry(d: FileSystemDirectoryEntry): Folder {
  return {
    name: d.name,
    file: (path) =>
      new Promise((ok) => {
        const none = () => ok(null);
        d.getFile(partsOf(path).join('/'), {}, (f) => (f as FileSystemFileEntry).file(ok, none), none);
      }),
    async names() {
      const out: string[] = [];
      const reader = d.createReader();
      // (given some at a time, none once all are)
      for (;;) {
        const some = await new Promise<FileSystemEntry[]>((ok) => reader.readEntries(ok, () => ok([])));
        if (!some.length) return out;
        out.push(...some.filter((x) => x.isFile).map((x) => x.name));
      }
    },
  };
}

/** A folder chosen by a file field: every file below it, by its path. */
function folderOfList(files: File[]): Folder {
  const at = new Map(files.map((f) => [partsOf(f.webkitRelativePath).slice(1).join('/'), f]));
  return {
    name: files[0].webkitRelativePath.split('/')[0],
    file: async (path) => at.get(partsOf(path).join('/')) ?? null,
    names: async () => [...at.keys()].filter((p) => !p.includes('/')),
  };
}

/** A folder asked for; null when the dialog was closed. */
export async function pickFolder(): Promise<Folder | null> {
  const pick = (window as { showDirectoryPicker?: (o: object) => Promise<FileSystemDirectoryHandle> }).showDirectoryPicker;
  if (pick) {
    try {
      return folderAt(await pick.call(window, { id: 'run', mode: 'read' }));
    } catch (e) {
      if ((e as DOMException)?.name === 'AbortError') return null;
    }
  }
  return new Promise((ok) => {
    const i = document.createElement('input');
    i.type = 'file';
    i.webkitdirectory = true;
    i.onchange = () => ok(i.files?.length ? folderOfList([...i.files]) : null);
    i.oncancel = () => ok(null);
    i.click();
  });
}

/** Where the recording of that key is, when a save can go back there. */
export function placeOf(key: string | null | undefined): Place | null {
  if (!key) return null;
  if (key.startsWith('/files/')) return served()?.save ? onServer(key) : null;
  const h = handles.get(key);
  return h ? inHandle(h) : null;
}
