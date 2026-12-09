// The definitions written in the app (the analysis settings' "Written here", crates/wireskein-view drafts.rs): a
// device pack, a protocol table or a marker dialect as its place in a definitions directory and its text. The core
// checks one (`PutDraft` in the tab in front: refused with why, nothing kept), then the whole lot goes to every tab
// (`SetDrafts`, shared as the definitions are) and is kept in this browser's storage for the next time. Device packs
// are read by the analysis here; protocol tables are kept and said to run in the desktop app (Python's).

import { cmd } from './core';
import type { DefinitionFile } from './defs';

const KEY = 'wireskein.drafts';

function load(): DefinitionFile[] {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? '[]');
    return Array.isArray(v) ? v.filter((x) => typeof x?.path === 'string' && typeof x?.text === 'string') : [];
  } catch {
    return [];
  }
}
let drafts: DefinitionFile[] = load();

function keep() {
  try {
    if (drafts.length) localStorage.setItem(KEY, JSON.stringify(drafts));
    else localStorage.removeItem(KEY);
  } catch {
    // no storage here: they last while the page is open
  }
}

/** The drafts kept in this browser, given to the core (at the start). */
export function restoreDrafts() {
  if (drafts.length) return cmd({ SetDrafts: drafts });
}

/** A draft's text (to edit it again). */
export const draftText = (path: string) => drafts.find((d) => d.path === path)?.text ?? '';

/** A draft put in (in place of one at its place): null when kept, else why it was refused. */
export async function putDraft(path: string, text: string): Promise<string | null> {
  path = path.trim();
  const o = await cmd({ PutDraft: { path, text } });
  if (!o.ok) return o.error ?? 'refused';
  const next = drafts.some((d) => d.path === path)
    ? drafts.map((d) => (d.path === path ? { path, text } : d))
    : [...drafts, { path, text }];
  drafts = next;
  keep();
  await cmd({ SetDrafts: drafts });
  return null;
}

/** A draft let go. */
export async function removeDraft(path: string) {
  drafts = drafts.filter((d) => d.path !== path);
  keep();
  return cmd({ SetDrafts: drafts });
}
