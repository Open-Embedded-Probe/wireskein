// The files opened and saved lately, where the browser gives their places (`places.ts`): kept in this browser's own
// database (a place cannot be written as text: the browser keeps it as it is) and listed on the start screen and in
// the File menu, as the desktop app's. Opened again, the browser asks the user whether the page may read the file.

import { createSignal } from 'solid-js';

const DB = 'wireskein';
const STORE = 'recent';
const MAX = 8;

interface Kept {
  id?: number;
  name: string;
  handle: FileSystemHandle & { queryPermission?(o: object): Promise<PermissionState>; requestPermission?(o: object): Promise<PermissionState> };
}

/** The recent files, the last first. */
export const [recentFiles, setRecentFiles] = createSignal<{ id: number; name: string }[]>([]);

const done = <T>(r: IDBRequest<T>) => new Promise<T>((ok, no) => ((r.onsuccess = () => ok(r.result)), (r.onerror = () => no(r.error))));

/** The store opened for `f`; nothing where there is no database (a private window). */
async function withStore<T>(mode: IDBTransactionMode, f: (s: IDBObjectStore) => Promise<T>): Promise<T | undefined> {
  try {
    const open = indexedDB.open(DB, 1);
    open.onupgradeneeded = () => open.result.createObjectStore(STORE, { keyPath: 'id', autoIncrement: true });
    const db = await done(open);
    try {
      return await f(db.transaction(STORE, mode).objectStore(STORE));
    } finally {
      db.close();
    }
  } catch {
    return undefined;
  }
}

const all = async () => ((await withStore('readonly', (s) => done(s.getAll() as IDBRequest<Kept[]>))) ?? []).reverse();
const show = async () => setRecentFiles((await all()).map((k) => ({ id: k.id!, name: k.name })));

/** The list read as the page starts. */
export const loadRecent = show;

/** A file just opened or saved, or a run's folder opened: the first of the list (once in it), the oldest let go. One after another: files opened
 * together come in the order they opened. */
export const lately = (handle: FileSystemHandle) => (turn = turn.then(() => put(handle)).catch(() => {}));
let turn = Promise.resolve();
async function put(handle: FileSystemHandle) {
  const kept = await all();
  const same = await Promise.all(kept.map((k) => k.handle.isSameEntry(handle).catch(() => false)));
  const gone = kept.filter((_, i) => same[i]);
  gone.push(...kept.filter((_, i) => !same[i]).slice(MAX - 1));
  await withStore('readwrite', async (s) => {
    for (const k of gone) s.delete(k.id!);
    await done(s.add({ name: handle.name, handle } satisfies Kept));
  });
  await show();
}

/** The place of a recent file, once the user lets the page read it (null: they did not). */
export async function recentPlace(id: number): Promise<FileSystemHandle | null> {
  const h = (await withStore('readonly', (s) => done(s.get(id) as IDBRequest<Kept | undefined>)))?.handle;
  if (!h) return null;
  const may = (await h.queryPermission?.({ mode: 'read' })) ?? 'granted';
  if (may === 'granted') return h;
  return (await h.requestPermission?.({ mode: 'read' }).catch(() => 'denied')) === 'granted' ? h : null;
}

/** The list let go (a browser others use too). */
export async function forgetRecent() {
  await withStore('readwrite', (s) => done(s.clear()));
  await show();
}
