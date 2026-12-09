// The definitions the analysis reads, chosen in the browser as the desktop app's settings take a directory: a
// definitions directory (its `devices/` packs read and `protocols/` tables run here; `markers/` are Python's) or packs
// chosen alone. Their texts go to the core (`SetDefinitionFiles`: crates/wireskein-view hints.rs reads them as it
// reads a directory on a disk), to every tab, and are kept in this browser's storage so the page reads them again
// when it opens.

import { cmd } from './core';

export interface DefinitionFile {
  path: string;
  text: string;
}
export interface DefinitionSet {
  name: string;
  files: DefinitionFile[];
}

const KEY = 'wireskein.definitions';
/** a file larger than this is not a definition (not read) */
const MAX_FILE = 1 << 20;

function load(): DefinitionSet[] {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? '[]');
    return Array.isArray(v) ? v.filter((x) => typeof x?.name === 'string' && Array.isArray(x.files)) : [];
  } catch {
    return [];
  }
}
let sets: DefinitionSet[] = load();

function keep() {
  try {
    if (sets.length) localStorage.setItem(KEY, JSON.stringify(sets));
    else localStorage.removeItem(KEY);
  } catch {
    // no storage here (a private window, too large): they last while the page is open
  }
}

/** The definitions kept in this browser, given to the core (at the start). */
export function restoreDefinitions() {
  if (sets.length) return cmd({ SetDefinitionFiles: sets });
}

/** The definitions in use set (kept, given to every tab). */
export function setDefinitions(next: DefinitionSet[]) {
  sets = next;
  keep();
  return cmd({ SetDefinitionFiles: sets });
}

/** Files chosen added as one set: a directory's (`webkitRelativePath`: its name first, the paths inside it after)
 * or device packs chosen alone (their names). One of the same name is replaced. */
export async function addDefinitionFiles(list: ArrayLike<File>, dir: boolean, name?: string) {
  const files: DefinitionFile[] = [];
  let top = '';
  for (const f of Array.from(list)) {
    const rel = (f as File & { webkitRelativePath?: string }).webkitRelativePath || f.name;
    const parts = rel.split('/');
    if (dir && parts.length > 1) top ||= parts[0];
    const path = dir && parts.length > 1 ? parts.slice(1).join('/') : f.name;
    if (!path.endsWith('.toml') || f.size > MAX_FILE) continue;
    files.push({ path, text: await f.text() });
  }
  const n = name ?? (dir ? top || 'definitions' : list.length === 1 ? list[0].name : `${list.length} packs`);
  return setDefinitions([...sets.filter((s) => s.name !== n), { name: n, files }]);
}

/** A set dropped. */
export function removeDefinitions(name: string) {
  return setDefinitions(sets.filter((s) => s.name !== name));
}

/** The browser's chooser: a directory (`dir`) or `.toml` files. */
export function pickDefinitions(dir: boolean) {
  const i = document.createElement('input');
  i.type = 'file';
  if (dir) i.webkitdirectory = true;
  else {
    i.accept = '.toml';
    i.multiple = true;
  }
  i.onchange = () => {
    if (i.files?.length) void addDefinitionFiles(i.files, dir);
  };
  i.click();
}
