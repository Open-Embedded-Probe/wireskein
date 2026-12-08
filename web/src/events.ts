// What changed in the app, told as events to scripts in the page (`window.wireskein`, script.ts), as the desktop
// app's `GET /api/events` tells them (docs/interface.md §7.1): each tab's core worker looks at its session
// (crates/wireskein-view events.rs: `opened`, `closed`, `analysis`, `jobs`, `jobs_done`, `marker`, `view`, ...), the
// screen adds `tabs`. Each event is numbered from 1 and carries `time` (Unix seconds), `kind`, and `tab` / `key` for
// a tab's; the last 2000 are kept. Also dispatched on `window` as a `wireskein-event` CustomEvent (`detail`: the
// event).

export interface AppEvent {
  id: number;
  time: number;
  kind: string;
  tab?: number;
  key?: number;
  [field: string]: unknown;
}

const KEPT = 2000;
let log: AppEvent[] = [];
let next = 1;
const wake = new Set<() => void>();
const listeners = new Map<string, Set<(e: AppEvent) => void>>();

/** The kinds the core tells and the screen's own. */
export const KINDS = [
  'opened', 'closed', 'analysis', 'jobs', 'jobs_done', 'capture', 'capture_end', 'marker', 'marker_removed', 'view',
  'confirm', 'error', 'tabs',
];

/** An event told: numbered, kept, given to whoever listens or waits. */
export function tell(e: Omit<AppEvent, 'id' | 'time'> & { time?: number }) {
  const ev = { ...e, id: next++, time: e.time ?? Date.now() / 1e3 } as AppEvent;
  log.push(ev);
  if (log.length > KEPT) log = log.slice(-KEPT);
  for (const f of [...(listeners.get(ev.kind) ?? []), ...(listeners.get('*') ?? [])]) {
    try {
      f(ev);
    } catch (err) {
      console.error('wireskein event listener:', err);
    }
  }
  try {
    window.dispatchEvent(new CustomEvent('wireskein-event', { detail: ev }));
  } catch {
    // (no window: a test)
  }
  for (const f of [...wake]) f();
}

/** `f` called with each event of `kind` (`'*'`: every kind) from now on; the function returned stops it. */
export function on(kind: string, f: (e: AppEvent) => void): () => void {
  let s = listeners.get(kind);
  if (!s) listeners.set(kind, (s = new Set()));
  s.add(f);
  return () => void s!.delete(f);
}

/** The events after `since` (without it: from now on) of `kinds` (all when empty), waited for up to `timeout`
 * seconds (a long poll, as the desktop's): `{events, next}`; ask from `next` again. */
export function eventsSince(since?: number | null, kinds?: string[] | null, timeout = 30): Promise<{ events: AppEvent[]; next: number }> {
  const from = since ?? next - 1;
  const want = (e: AppEvent) => e.id > from && (!kinds?.length || kinds.includes(e.kind));
  const now = () => log.filter(want);
  const have = now();
  if (have.length || timeout <= 0) return Promise.resolve({ events: have, next: have.length ? have[have.length - 1].id : from });
  return new Promise((res) => {
    const done = () => {
      const got = now();
      if (!got.length && !timedOut) return;
      wake.delete(done);
      clearTimeout(timer);
      res({ events: got, next: got.length ? got[got.length - 1].id : from });
    };
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      done();
    }, Math.min(timeout, 300) * 1e3);
    wake.add(done);
  });
}
