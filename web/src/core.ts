// The screen's side of the core workers: commands and requests sent to the one in front, its state and strings as
// signals, and the frame loop (once per animation frame while something moves: every wave panel and list in view
// asked for at once, their answers drawn at the animation frame after they come; one request out at a time).
//
// Several recordings open as tabs: a core worker each (its own session, engines and summary workers: a tab's jobs go
// on behind). The screen talks to the tab in front; another brought to the front sends its lists and state afresh.
// The language and the keys are shared: their commands go to every tab.

import { createSignal } from 'solid-js';
import type { Cmd, FrameJson, FrameReply, FrameRequest, Outcome, PointerEv, ToCore } from './protocol';
import { tell } from './events';
import { onDisk } from './places';
import { compileOnce, sendWasm } from './wasm';
import wasmUrl from './wasm-pkg/wireskein_view_wasm_bg.wasm?url';

/** The wasm compiled once for the page: each tab's core worker is sent it (and hands it on to its own workers),
 * rather than each of them fetching and compiling it again. */
export const pageWasm = compileOnce(wasmUrl);

// (the page's parameters the worker reads go as its name)
const workerName = JSON.stringify({ summaryWorkers: new URLSearchParams(location.search).get('summaryWorkers') ?? undefined });
let nextId = 1;
/** What waits for a worker's answer, by its id. `gone`: told when the tab asked is closed first (its worker answers no
 * more); without one it is let go (what the screen of that tab was to do with the answer). */
const pending = new Map<number, { w: Worker; res: (v: unknown) => void; gone?: (e: Error) => void }>();

export const [ready, setReady] = createSignal(false);
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export type State = any;
// (a write shows at the next flush: what is read back at once is the front tab's `state`, below)
export const [st, setStSignal] = createSignal<State>(null);

/** A tab: its core worker and its state (the last that came while it was in front: its title, what is unsaved). */
interface Tab {
  key: number;
  worker: Worker;
  ready: boolean;
  whenReady: Promise<void>;
  setReadyTab: () => void;
  state: State;
  /** its core stopped by a fault (its memory all taken): it answers nothing more */
  dead?: boolean;
  /** its state being asked for while it is behind (`lookBehind`) */
  looking?: boolean;
  /** the name the user gave it (shown in place of its recording's title) */
  name?: string;
}
let tabList: Tab[] = [];
let nextTab = 1;
/** The key of the tab in front, as the screen shows it; the code here reads `front` (a write to a signal shows only
 * at the next flush, and a script switches a tab and asks for the tabs at once). */
export const [activeKey, setActiveKey] = createSignal(0);
let front = 0;
const setFront = (key: number) => setActiveKey((front = key));
/** The tab in front's state now: kept in its `Tab`, shown through `st`. */
const frontTab = () => tabList.find((x) => x.key === front);
const stateOf = (x: Tab | undefined) => x?.state ?? null;
/** The captures started in the page so far, the most any tab's core said (`captures` of its state). */
let captured = 0;
function setSt(s: State) {
  captured = Math.max(captured, Number(s.captures) || 0);
  const x = frontTab();
  if (x) x.state = s;
  setStSignal(s);
  return s;
}
/** The tabs as the bar shows them (changes when one is added, removed, brought to the front). */
export const [tabsShown, setTabsShown] = createSignal<{ key: number; state: State; name?: string }[]>([]);
let tabsTold = '';
const showTabs = () => {
  const rows = tabList.map((x) => ({ key: x.key, state: x.key === front ? null : x.state, name: x.name }));
  setTabsShown(rows);
  // the scripts told when the tabs changed (added, closed, moved, the one in front)
  const now = JSON.stringify([front, tabList.map((x) => x.key)]);
  if (now !== tabsTold) {
    if (tabsTold) tell({ kind: 'tabs', front: tabList.findIndex((x) => x.key === front), tabs: tabList.length });
    tabsTold = now;
  }
  return rows;
};
/** The names given to the tabs, by their recording (its URL, else its name and length: a file's key is this page's
 * alone), kept in this browser's
 * storage: a recording opened again gets its tab's name back. */
const TAB_NAMES = 'wireskein.tabNames';
const TAB_NAMES_MAX = 200;
const recordingKey = (s: State): string | null =>
  s?.doc ? (urlOf(s) ?? `${s.doc.title}|${s.doc.n_ticks}`) : null;
/** The URL a tab's recording was fetched from, if it was. */
const urlOf = (s: State): string | null => (onDisk(s?.doc?.origin) ? null : s?.doc?.origin || null);
function tabNames(): [string, string][] {
  try {
    const v = JSON.parse(localStorage.getItem(TAB_NAMES) ?? '[]');
    return Array.isArray(v) ? v : [];
  } catch {
    return [];
  }
}
function keepTabName(rec: string, name: string | undefined) {
  const all = tabNames().filter(([k]) => k !== rec);
  if (name) all.push([rec, name]);
  try {
    localStorage.setItem(TAB_NAMES, JSON.stringify(all.slice(-TAB_NAMES_MAX)));
  } catch {
    // no storage here (a private window): the name lasts while the page is open
  }
}
/** The name kept for a recording's tab, if any. */
export const tabNameOf = (s: State) => {
  const rec = recordingKey(s);
  return rec ? tabNames().find(([k]) => k === rec)?.[1] : undefined;
};
/** Tab `key` named (empty: its recording's title again); kept for its recording. */
export function renameTab(key: number, name: string | null) {
  const x = tabList.find((t) => t.key === key);
  if (!x) return;
  x.name = name?.trim() || undefined;
  const rec = recordingKey(x.state);
  if (rec) keepTabName(rec, x.name);
  showTabs();
}
/** Tab `key` moved to place `to` (the others closing up); the tab in front stays in front. */
export function moveTab(key: number, to: number) {
  const from = tabList.findIndex((t) => t.key === key);
  if (from < 0 || to < 0 || to >= tabList.length || from === to) return;
  const [x] = tabList.splice(from, 1);
  tabList.splice(to, 0, x);
  showTabs();
}
/** The tab whose name is being typed in the bar (`UiAction::RenameTab`, a double click). */
export const [renaming, setRenaming] = createSignal<number | null>(null);
/** The commands every tab takes (the language, the keys, snapping, the definitions, reading again by itself), the last of each
 * kind: a new tab is given them too. */
const shared = new Map<string, Cmd>();
const sharedKind = (c: Cmd) => (typeof c === 'object' ? Object.keys(c)[0] : c);
const SHARED = new Set(['SetLang', 'SetLocale', 'BindKey', 'UnbindKey', 'SetKeymap', 'SetDefinitionFiles', 'SetDrafts', 'SetAutoReload', 'SetSnap']);

const STRETCH = Math.min(300, Math.max(0, Math.round(Number(new URLSearchParams(location.search).get('stretch') ?? 0) || 0)));

/** The ids of the sessions open with OEP probes, by unit, kept in this browser's storage: a page closed in the middle of
 * a capture leaves its probe locked until its lease runs out, and the next one ends that session by its id. */
const SESSIONS = 'wireskein.oepSessions';
function sessions(): Record<string, string> {
  try {
    const v = JSON.parse(localStorage.getItem(SESSIONS) ?? '{}');
    return v && typeof v === 'object' ? v : {};
  } catch {
    return {};
  }
}
function keepSession(unit: string, text: string) {
  const all = { ...sessions(), [unit]: text };
  if (!text) delete all[unit];
  try {
    localStorage.setItem(SESSIONS, JSON.stringify(all));
  } catch {
    // no storage here (a private window): the lease runs out by itself
  }
  for (const x of tabList) x.worker.postMessage({ t: 'kept', kept: all });
}

function makeTab(): Tab {
  const w = new Worker(new URL('./core.worker.ts', import.meta.url), { type: 'module', name: workerName });
  void pageWasm.then((m) => sendWasm(w, m));
  let setReadyTab = () => {};
  const whenReady = new Promise<void>((res) => (setReadyTab = res));
  const tab: Tab = { key: nextTab++, worker: w, ready: false, whenReady, setReadyTab, state: null };
  w.onmessage = (e: MessageEvent) => onMessage(tab, e);
  // a stop inside it (its memory all taken, or a fault): nothing in its tab answers from then on, so it is said
  w.onerror = (e) => {
    console.error('core worker:', e.message);
    // (a fault of the wasm itself, not an answer it could not give: what it held is gone with it)
    if (/RuntimeError|recursive use of an object/.test(e.message ?? '')) {
      tab.dead = true;
      letGo(w, 'the tab has stopped');
    }
    setLastError(t('web.core_stopped'));
  };
  w.postMessage({ t: 'kept', kept: sessions() });
  // (stretch=50 in the URL: every text half as long again, to try the screen for a language of longer words)
  if (STRETCH > 0) w.postMessage({ t: 'stretch', percent: STRETCH });
  // the shared settings first (the keys bound, in order; the language)
  for (const [k, c] of shared) if (k !== 'BindKey' && k !== 'UnbindKey') w.postMessage({ t: 'cmd', cmd: c });
  for (const c of keyLog) w.postMessage({ t: 'cmd', cmd: c });
  tabList.push(tab);
  return tab;
}
/** The keys bound and unbound since the page opened, in order (a new tab replays them). */
const keyLog: Cmd[] = [];

let worker: Worker = (() => {
  const t = makeTab();
  setFront(t.key);
  showTabs();
  return t.worker;
})();

/** Tab `key` brought to the front: the screen's frames, lists and state from its worker from now on. */
export function switchTab(key: number) {
  const to = tabList.find((x) => x.key === key);
  const from = frontTab();
  if (!to || to === from) return;
  worker = to.worker;
  setFront(key);
  inFlight = false;
  answer = null;
  lastFrame = new Map();
  setReady(to.ready);
  if (to.state) setStSignal(to.state);
  send({ t: 'fresh' });
  // (a core each: the captures taken in the other tabs, so that no two recordings of the page share a name)
  send({ t: 'captures', n: captured });
  showTabs();
  if (to.ready) loadTexts(to.state);
  requestDraw();
}

/** A new empty tab after the one in front, brought to the front once its worker is ready; its views and lists as
 * many as the dock's panels show. */
export async function newTab() {
  const s = stateOf(frontTab());
  const views = (s?.views ?? []).length;
  const lists = (s?.lists ?? []).length;
  const t = makeTab();
  // after the one in front
  const at = tabList.findIndex((x) => x.key === front);
  tabList = tabList.filter((x) => x !== t);
  tabList.splice(at + 1, 0, t);
  await t.whenReady;
  for (let k = 1; k < views; k++) t.worker.postMessage({ t: 'cmd', cmd: 'AddView' });
  if (views > 1) t.worker.postMessage({ t: 'cmd', cmd: { FocusView: 1 } });
  for (let k = 1; k < lists; k++) t.worker.postMessage({ t: 'cmd', cmd: 'AddList' });
  switchTab(t.key);
  return t;
}

/** A tab being closed: its question about what is unsaved answered (`checkClosing`). */
let closing: number | null = null;

/** Tab `key` closed: its recording let go through the core's question when something is unsaved (the tab goes once
 * it is answered save or discard; cancelled, it stays). The last tab stays, empty. */
export async function closeTab(key: number) {
  const x = tabList.find((t) => t.key === key);
  if (!x) return;
  // (one whose core has stopped answers no question: it goes, and an empty one takes the last one's place)
  if (x.dead) {
    if (tabList.length < 2) await newTab();
    return removeTab(key);
  }
  switchTab(key);
  // (this tab's, wherever the user goes meanwhile)
  const s = await tabStateNow(key);
  if (!s?.doc && !s?.run && !s?.at_stake) return removeTab(key);
  await cmdOf(key, 'Close');
  const now = await tabStateNow(key);
  if (now?.confirm) closing = key;
  else if (!now?.doc) removeTab(key);
}

/** After a state `s` came: the tab being closed gone once nothing is asked and its recording is let go. */
function checkClosing(s: State) {
  if (closing === null) return;
  if (closing !== front) return void (closing = null);
  if (s?.confirm) return;
  const key = closing;
  closing = null;
  if (!s?.doc) removeTab(key);
}

function removeTab(key: number) {
  if (tabList.length < 2) return;
  const i = tabList.findIndex((x) => x.key === key);
  if (i < 0) return;
  if (key === front) switchTab(tabList[i + 1 < tabList.length ? i + 1 : i - 1].key);
  const [{ worker: w }] = tabList.splice(i, 1);
  w.terminate();
  letGo(w, 'the tab was closed');
  showTabs();
}

/** What waited for the answers of `w`, which gives no more: told, or let go. */
function letGo(w: Worker, why: string) {
  for (const [id, p] of pending) {
    if (p.w !== w) continue;
    pending.delete(id);
    p.gone?.(new Error(why));
  }
  // (what waited for its turn does not wait for one that never ends)
  turn = Promise.resolve();
}

/** What is asked for one after another (files dropped while others open: each looks for a tab that holds nothing). */
let turn: Promise<unknown> = Promise.resolve();
export function inTurn<T>(f: () => Promise<T>): Promise<T> {
  const mine = turn.then(f, f);
  turn = mine.catch(() => {});
  return mine;
}

/** The next (or previous) tab brought to the front. */
export function stepTab(forward: boolean) {
  const n = tabList.length;
  const i = tabList.findIndex((x) => x.key === front);
  switchTab(tabList[(i + (forward ? 1 : n - 1)) % n].key);
}

/** Tab `key`'s recording opened in a new browser window: this app with `?file=` its URL (its part, the language and
 * the tab's name carried); the tab let go here unless something in it is not saved. Only a recording fetched from a
 * URL can be (one dropped or picked is in this page alone). */
export function detachTab(key: number): 'opened' | 'kept' | 'no-url' | 'blocked' {
  const x = tabList.find((t) => t.key === key);
  const s = x?.state;
  const url = urlOf(s);
  if (!x || !url) return 'no-url';
  const q = new URLSearchParams(location.search);
  for (const k of ['file', 'synth', 'run', 'ref', 'bench', 'part', 'name']) q.delete(k);
  q.set('file', url);
  if (s?.doc?.part) q.set('part', String(s.doc.part));
  if (s?.lang) q.set('lang', String(s.lang));
  if (x.name) q.set('name', x.name);
  // (a window the browser held back: the tab stays, or its recording would be open nowhere)
  if (!window.open(`${location.pathname}?${q}`, '_blank')) return 'blocked';
  if (s?.at_stake) return 'kept';
  void closeTab(key);
  return 'opened';
}

/** The tabs as the automation tells them (`GET /api/tabs`): index, key, title, name, recording, file, front, busy,
 * unsaved. */
export function tabsInfo() {
  return tabList.map((x, index) => {
    const s = x.state;
    return {
      index,
      key: x.key,
      title: x.name ?? s?.doc?.title ?? '',
      name: x.name ?? null,
      recording: s?.doc?.title ?? null,
      file: urlOf(s),
      front: x.key === front,
      busy: !!s?.busy,
      unsaved: !!s?.unsaved,
    };
  });
}
/** The key of tab `index` (the one in front when undefined); null when there is none. */
export function tabKeyAt(index?: number | null): number | null {
  if (index === undefined || index === null) return front;
  return tabList[index]?.key ?? null;
}
/** A request to tab `key`'s core worker (any tab, in front or behind). */
export function requestTab<T>(key: number, m: ToCore, transfer: Transferable[] = []): Promise<T> {
  const x = tabList.find((t) => t.key === key);
  if (!x) return Promise.reject(new Error(`no tab ${key}`));
  if (x.dead) return Promise.reject(new Error(t('web.core_stopped')));
  const id = nextId++;
  sent++;
  return new Promise<T>((res, gone) => {
    pending.set(id, { w: x.worker, res: res as (v: unknown) => void, gone });
    x.worker.postMessage({ ...m, id } as ToCore, transfer);
  });
}
/** What only the screen does, asked for by the core (`Outcome::Ui`): done as a command's outcome is. */
export const uiAction = (ui: unknown) => took({ ok: true, ui } as Outcome, front);
/** A wave view's panel size as shown (CSS px), if it is shown. */
export function waveSize(id: number) {
  for (const w of waves) if (w.id === id) return w.size();
  return null;
}
/** A character's width in the annotations' font (CSS px). */
export const charWidth = () => charPx;

/** Whether any tab would lose something (what is unsaved, a capture under way): the page leaving asks then. */
export const anyAtStake = () => tabList.some((x) => !x.dead && x.state?.at_stake);

/** A tab for a recording to open in: the one in front when it holds none, else a new one. Its worker asked what it
 * holds now: the state kept here comes with the frames, and a recording opened a moment ago may not have come yet
 * (two opened one after the other went into the same tab, the second in place of the first). Its key: what is opened
 * goes there, whatever tab the user brought to the front meanwhile. */
export async function tabToOpenIn(): Promise<number> {
  const x = frontTab();
  if (x && !x.dead) {
    const s = await tabStateNow(x.key);
    if (!s?.doc && !s?.run && !s?.at_stake) return x.key;
  }
  return (await newTab()).key;
}
export const [texts, setTexts] = createSignal<Record<string, string>>({});
export const [dark, setDark] = createSignal(new URLSearchParams(location.search).get('light') !== '1');
export const [busy, setBusy] = createSignal(false);
/** What went wrong last, on the status bar: until the next command that goes well. */
export const [lastError, setLastError] = createSignal<string | null>(null);
/** Why the recording last asked for did not open, and in which tab: said on that tab's start screen until another is
 * asked for or there is one (the commands given meanwhile, the page's own as it starts among them, leave it). */
const [unopened, setUnopened] = createSignal<{ tab: number; why: string } | null>(null);
export const notOpened = () => (unopened()?.tab === activeKey() ? unopened()!.why : null);
let unopenedTab: number | null = null;
/** Until when it stays on the status bar whatever goes well meanwhile: opened beside others that did, the screen's own
 * commands for those (their views, their settings) took it away before it could be read. */
let heldUntil = 0;
const HELD_MS = 8000;
export function sayNotOpened(why: string | null, tab = front) {
  unopenedTab = why === null ? null : tab;
  setUnopened(why === null ? null : { tab, why });
  heldUntil = why === null ? 0 : performance.now() + HELD_MS;
  if (why !== null) setLastError(why);
}

/** A string of the core's catalogue in the session's language (its key when it has none). */
export const t = (key: string) => texts()[key] ?? key;

/** The messages sent to the core workers, counted (a worker answers in the order it is sent them). */
let sent = 0;
/** The count when the frame out was asked for, and when the state taken last was asked for (`frontStateNow`): a
 * frame asked for before it carries an older state, not taken. */
let frameSent = 0;
let stateSent = 0;

function send(m: ToCore, transfer: Transferable[] = []) {
  sent++;
  worker.postMessage(m, transfer);
}

function request<T>(m: ToCore, transfer: Transferable[] = []): Promise<T> {
  const id = nextId++;
  return new Promise<T>((res) => {
    pending.set(id, { w: worker, res: res as (v: unknown) => void });
    send({ ...m, id } as ToCore, transfer);
  });
}

/** Outcomes the app acts on (an export to save, a frontend action). */
let onOutcome: (o: Outcome, tab: number) => void = () => {};
/** `f`: an outcome, and the key of the tab it is of (the user may have gone to another since it was asked for). */
export function setOutcomeHandler(f: (o: Outcome, tab: number) => void) {
  onOutcome = f;
}
/** Counts the keys changed by an undo or redo (`Outcome::keymap`): what lists them reads them again. */
export const [keysChanged, setKeysChanged] = createSignal(0);

function took(o: Outcome, tab: number) {
  if (o.keymap) {
    // an undo or redo of a key bound: every tab's keys as this one's, and a new tab's too
    const c = { SetKeymap: o.keymap };
    keyLog.push(c);
    for (const x of tabList) if (x.key !== tab) x.worker.postMessage({ t: 'cmd', cmd: c });
    setKeysChanged((n) => n + 1);
  }
  if (!o.ok && o.error) setLastError(o.error);
  else if (o.ok) {
    const [why, left] = [lastError(), heldUntil - performance.now()];
    if (left <= 0) setLastError(null);
    else if (why) setTimeout(() => lastError() === why && setLastError(null), left);
  }
  onOutcome(o, tab);
  requestDraw();
  return o;
}

/** Something asked of the tab in front whose outcome is acted on as that tab's. */
function ask(m: ToCore, transfer: Transferable[] = []): Promise<Outcome> {
  const tab = front;
  return request<Outcome>(m, transfer).then((o) => took(o, tab));
}
/** The same of tab `tab`, whichever is in front. */
const askTab = (tab: number, m: ToCore, transfer: Transferable[] = []) => requestTab<Outcome>(tab, m, transfer).then((o) => took(o, tab));
/** A command to tab `tab`: what goes on after something was waited for is that tab's, not the one in front's then. */
export const cmdOf = (tab: number, c: Cmd) => askTab(tab, { t: 'cmd', cmd: c });

/** A command a tab made from now on is given (the rules of automated actions as last kept: `auto.tsx`). */
export function shareWithNewTabs(kind: string, c: Cmd) {
  shared.set(kind, c);
}

export const cmd = (c: Cmd) => {
  // the language and the keys are every tab's
  const kind = sharedKind(c);
  if (SHARED.has(kind)) {
    if (kind === 'BindKey' || kind === 'UnbindKey' || kind === 'SetKeymap') keyLog.push(c);
    // (the browser's languages and the one chosen are one setting: the last of the two)
    else shared.set(kind === 'SetLocale' ? 'SetLang' : kind, c);
    for (const x of tabList) if (x.worker !== worker) x.worker.postMessage({ t: 'cmd', cmd: c });
  }
  return ask({ t: 'cmd', cmd: c });
};
export const runId = (id: string) => ask({ t: 'run', cmd: id });
/** A text typed into a field of the ribbon, sent as the command the core makes of it (`fields::Typed::edit`). */
export const typed = (edit: string, text: string) => ask({ t: 'typed', edit, text });
/** How each group of a band is shown in its room: 'open', 'folded' (a button of its caption and value) or 'over'
 * (under » at the band's end); `narrow`: all folded (the core's `ribbon::folds`, the same as the desktop app's). */
export type Fit = 'open' | 'folded' | 'over';
export const fitBand = (band: { groups: { open: number; folded: number; keep: number }[]; room: number; gap: number; more: number; narrow?: boolean }) =>
  request<{ band: Fit[] | null }>({ t: 'fit', asked: { band } }).then((r) => r.band ?? []);
/** What the line of results shows in its room (the core's `results::fit_line`). */
export interface LineFit {
  facts: boolean;
  head_cut: number | null;
  problems: number[];
  buses: number[];
  hidden: number;
}
export const fitLine = (line: { total: number; head: number; fixed: number; facts: number; problems: number[]; buses: number[] }) =>
  request<{ line: LineFit | null }>({ t: 'fit', asked: { line } }).then((r) => r.line);
/** The buses' chips a results list shows in its row, by their indices among those measured, and how many go under
 * "N more" (the core's `listpick::fit_chips`): the one chosen (`on`) is always among those shown. */
export const fitChips = (chips: { room: number; chips: number[]; more: number; on: number | null }) =>
  request<{ chips: { shown: number[]; more: number } | null }>({ t: 'fit', asked: { chips } }).then((r) => r.chips);
export const key = (ctrl: boolean, shift: boolean, alt: boolean, k: string) => {
  const tab = front;
  return request<Outcome>({ t: 'key', ctrl, shift, alt, key: k }).then((o) => (o.bound ? took(o, tab) : o));
};
/** Files opened together, by the recordings they are: their places in the list and, of tables of one time that are a
 * channel each (an oscilloscope's CSVs), the one CSV they make. */
export const together = (names: string[], bytes: ArrayBuffer, sizes: number[]) =>
  request<{ files: number[]; name?: string; text?: string }[]>({ t: 'together', names, bytes, sizes }, [bytes]);
/** A recording's bytes opened, in a tab of its own (the one in front when it holds none; `at`: in that tab, through
 * its question about what is unsaved); `origin`: the URL they were fetched from (a save goes back
 * there when served by `wireskein gui`). */
export const openBytes = async (name: string, bytes: ArrayBuffer, part = 0, origin?: string, at?: number) => {
  const tab = at ?? (await tabToOpenIn());
  const o = await askTab(tab, { t: 'open', name, bytes, part, origin }, [bytes]);
  sayNotOpened(o.ok ? null : (o.error ?? null), tab);
  // its state at once (the tab's title and the name it was given), not at the next frame
  await tabStateNow(tab);
  return o;
};
/** A made-up recording, in a tab of its own (as `openBytes`). */
export const openSynth = async (changes: number, lines = 16) => {
  const tab = await tabToOpenIn();
  return cmdOf(tab, { OpenSynth: { changes, lines } });
};
/** The delay table's rows `first..first + count` (as text). */
export const delayRows = (first: number, count: number) =>
  request<Record<string, unknown>[]>({ t: 'delayRows', first, count });
/** Every period's rows `first..first + count` (as text). */
export const periodRows = (first: number, count: number) =>
  request<Record<string, unknown>[]>({ t: 'periodRows', first, count });
/** Capture `capture` of the run open in tab `tab`, from its bytes (`part`: its number in the file, -1 the first). */
export const openRunCaptureBytes = (tab: number, capture: number, name: string, bytes: ArrayBuffer, part: number, origin: string) =>
  askTab(tab, { t: 'runCapture', capture, name, bytes, part, origin }, [bytes]);

/** What the server that serves the app answers (`wireskein gui`'s /api/info): it writes a recording back and gives
 * runs; null: a static host (saves are downloads, no runs). */
export interface Served {
  wireskein: string;
  api: number;
  save: boolean;
  runs: boolean;
  /** a run's report made in the background, its progress polled (API 4) */
  run_progress?: boolean;
}
export const [served, setServed] = createSignal<Served | null>(null);
export async function probeServer() {
  try {
    // the page's own answer says whether it came from `wireskein gui` (a static host has no /api/ to ask)
    const head = await fetch(location.pathname, { method: 'HEAD', credentials: 'same-origin' });
    if (!head.headers.get('x-wireskein-gui')) return setServed(null);
    const r = await fetch('/api/info', { credentials: 'same-origin' });
    const j = r.ok && (r.headers.get('content-type') ?? '').startsWith('application/json') ? await r.json() : null;
    return setServed(j && typeof j.api === 'number' ? (j as Served) : null);
  } catch {
    return setServed(null);
  }
}
/** A message that is not an error (a file saved). */
export const [notice, setNotice] = createSignal<string | null>(null);

// ---------------------------------------------------------------------------------------------- the rules' notices

const NOTICES_KEY = 'wireskein.browser_notices';
/** The rules' notices shown by the browser too: 'on' (and allowed), 'off', or 'denied' (the browser refused). */
export const [browserNotices, setNoticesSignal] = createSignal<'on' | 'off' | 'denied'>(
  (() => {
    try {
      const on = localStorage.getItem(NOTICES_KEY) === 'on';
      if (!on || !('Notification' in window)) return 'off';
      return Notification.permission === 'granted' ? 'on' : Notification.permission === 'denied' ? 'denied' : 'off';
    } catch {
      return 'off';
    }
  })(),
);

/** The browser's notices turned on (its permission asked for first, when not given yet) or off; kept here. */
export async function setBrowserNotices(on: boolean) {
  let v: 'on' | 'off' | 'denied' = 'off';
  if (on && 'Notification' in window) {
    const p = Notification.permission === 'default' ? await Notification.requestPermission() : Notification.permission;
    v = p === 'granted' ? 'on' : p === 'denied' ? 'denied' : 'off';
  }
  setNoticesSignal(v);
  try {
    if (v === 'on') localStorage.setItem(NOTICES_KEY, 'on');
    else localStorage.removeItem(NOTICES_KEY);
  } catch {
    // no storage here: for while the page is open
  }
}

/** A rule's notice shown by the browser (when turned on and allowed). */
function browserNotice(text: string) {
  if (browserNotices() !== 'on' || !('Notification' in window) || Notification.permission !== 'granted') return;
  try {
    new Notification('WireSkein', { body: text, tag: 'wireskein-auto' });
  } catch {
    // (a browser that only notifies from a service worker: the notice in the status line stays)
  }
}

/** A rule's sound: a short tone (Web Audio; a page the user has not touched yet may stay silent). */
export function beep() {
  const C = window.AudioContext;
  if (!C) return;
  const a = new C();
  const o = a.createOscillator();
  const g = a.createGain();
  o.frequency.value = 880;
  g.gain.setValueAtTime(0.2, a.currentTime);
  g.gain.exponentialRampToValueAtTime(0.001, a.currentTime + 0.35);
  o.connect(g).connect(a.destination);
  o.onended = () => void a.close();
  o.start();
  o.stop(a.currentTime + 0.35);
  beeps++;
}
/** The tones played (the smoke test reads it). */
let beeps = 0;
export const beepsPlayed = () => beeps;
/** A recording opened as the reference beside the one open (compared, aligned in time). */
export const openReference = (name: string, bytes: ArrayBuffer, tab = front) => askTab(tab, { t: 'reference', name, bytes }, [bytes]);
/** A recording captured with the one open in tab `tab` shown under it (a file holds the alignment of the two). */
export const openBeside = (tab: number, name: string, bytes: ArrayBuffer, origin = '') =>
  askTab(tab, { t: 'beside', name, bytes, origin }, [bytes]);
/** What tells which files opened together were captured together (null: no WireSkein file), and those files by it: each
 * list's first is the recording the others are shown under. */
export const laidOf = (name: string, bytes: ArrayBuffer) => request<unknown>({ t: 'laid', name, bytes }, [bytes]);
export const setsOf = (laid: unknown[]) => request<number[][]>({ t: 'sets', laid });
export const pointer = (view: number, ev: PointerEv) => {
  requestDraw();
  return request<Outcome>({ t: 'ptr', view, ev });
};
export const palette = (q: string) => request<{ id: string; label: string; keys: string[] }[]>({ t: 'palette', q });
export const keysList = () => request<{ id: string; label: string; keys: string[] }[]>({ t: 'keys' });
export const protocols = () => request<Protocol[]>({ t: 'protocols' });
/** The starting points of a definition written here (the core's `drafts::TEMPLATES`). */
export const draftTemplates = () => request<{ key: string; path: string; text: string }[]>({ t: 'draft_templates' });
/** A definition's text as the editor shows it (the core's `draft_text`): its pieces and what may be written at the
 * cursor, offsets in UTF-16 code units. */
export interface DraftInfo {
  tokens: [number, number, string][];
  from: number;
  items: { label: string; insert: string; detail: string }[];
}
export const draftInfo = (path: string, text: string, cursor: number) =>
  request<DraftInfo>({ t: 'draft_text', path, text, cursor });
export const rangeBytes = (capId: string) =>
  request<{ ok: boolean; name?: string; bytes?: ArrayBuffer; error?: string }>({ t: 'range', capId });
/** The range asked to be opened in a tab of its own (`UiAction::OpenRangeTab`), once, as a file's bytes. */
export const tabRangeBytes = (capId: string) =>
  request<{ ok: boolean; name?: string; bytes?: ArrayBuffer; error?: string }>({ t: 'tabRange', capId });
/** A capture started while a recording is open (`UiAction::CaptureInTab`): taken in a new tab after the one in
 * front (its core is another: the form goes with the command), the recording open stays as it is. */
export async function captureInTab() {
  const r = await request<{ ok: boolean; cmd?: Cmd }>({ t: 'captureHandoff' });
  if (!r.ok || !r.cmd) return;
  await cmdOf((await newTab()).key, r.cmd);
}
/** "A file per marker": how many there are (`i` < 0), or the `i`-th as a file's bytes. */
export const markerFile = (i: number, capId: string) =>
  request<{ ok: boolean; n?: number; name?: string; bytes?: ArrayBuffer; error?: string }>({ t: 'markerFile', i, capId });
/** The core's state now (`take`: the screen keeps it as the tab's, `frontStateNow`). */
export const stateNow = (take = false) => request<State>({ t: 'state', take });
/** A terminal's rows [first, first + count) (`Core::terminal`). */
export const terminalRows = (term: number, first: number, count: number) =>
  request<{ len: number; first: number; rows: [number, string, string, number, boolean, boolean, boolean][]; scroll: number | null }>({
    t: 'terminal',
    term,
    first,
    count,
  });
/** Text put on the clipboard; false where the browser does not let the page. */
export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}
/** A terminal's rows as text to copy. */
export const terminalText = (term: number) => request<string>({ t: 'termText', term });

export interface Protocol {
  name: string;
  /** as the screen writes it */
  title: string;
  role_sets: { name: string; many: boolean; optional: boolean }[][];
  settings: { key: string; label: string; kind: { int?: [number, number]; float?: [number, number]; choice?: unknown[] } }[];
}

// ------------------------------------------------------------------------------------------------ the frame loop

export interface WaveSink {
  id: number;
  size(): { w: number; h: number } | null;
  draw(inst: Float32Array, frame: FrameJson): void;
}
export interface ListSink {
  id: number;
  want(): { first: number; count: number } | null;
  rows(json: string): void;
}
const waves = new Set<WaveSink>();
const lists = new Set<ListSink>();
export function addWave(w: WaveSink) {
  waves.add(w);
  requestDraw();
  return () => waves.delete(w);
}
export function addList(l: ListSink) {
  lists.add(l);
  requestDraw();
  return () => lists.delete(l);
}

let dirty = true;
let inFlight = false;
let lastSent = 0;
let lastFrame = new Map<number, number>();
let charPx = 6.6;
/** what the next frame request carries for the bench */
export const benchQueue: { zoom: number; frame: number; sweep: boolean }[] = [];
/** each frame: when it went, when it came, the worker's and the wasm's time (the speed panel, the bench) */
export const perf = {
  frames: 0,
  last: { worker: 0, wasm: 0, roundTrip: 0, draw: 0, shapes: 0 },
  mem: { wasm: 0, summaries: 0 },
  timings: {} as Record<string, number | null>,
  firstPaint: null as number | null,
};
const frameHooks = new Set<(r: FrameReply, roundTrip: number) => void>();
export function onFrame(f: (r: FrameReply, roundTrip: number) => void) {
  frameHooks.add(f);
  return () => frameHooks.delete(f);
}
/** Each animation frame that shows a new picture (one drawn since the last): its time (the bench's frame times:
 * what the screen shows, not when the answers came). */
const presentHooks = new Set<(t: number) => void>();
export function onPresent(f: (t: number) => void) {
  presentHooks.add(f);
  return () => presentHooks.delete(f);
}
/** the core worker's answer come in, drawn at the next animation frame (what the screen shows next) */
let answer: { r: FrameReply; roundTrip: number; asked: number } | null = null;
let continuous = false;
export function setContinuous(on: boolean) {
  continuous = on;
  requestDraw();
}
export function requestDraw() {
  dirty = true;
}
let moving = false;

function measureChar() {
  const c = document.createElement('canvas').getContext('2d')!;
  c.font = '11px ui-monospace, SFMono-Regular, Menlo, Consolas, monospace';
  charPx = c.measureText('0').width || 6.6;
}

// Each animation frame: the answer that came in since the last one drawn (here, so the picture changes in step with
// the screen however late in the frame it came), then the next frame asked for: the core worker makes it while this
// one is shown (it has a frame's time for it; one request out at a time).
function tick(ts: number) {
  requestAnimationFrame(tick);
  if (answer) {
    const a = answer;
    answer = null;
    drawAnswer(a.r, a.roundTrip, a.asked);
    if (a.r.views.length) for (const f of presentHooks) f(ts);
  }
  if (!ready() || inFlight) return;
  if (!(dirty || busy() || moving || continuous)) return;
  const now = performance.now();
  const views: FrameRequest['views'] = [];
  for (const w of waves) {
    const s = w.size();
    if (!s || s.w < 20 || s.h < 20) continue;
    const prev = lastFrame.get(w.id) ?? now;
    views.push({ id: w.id, w: s.w, h: s.h, dt: (now - prev) / 1e3 });
    lastFrame.set(w.id, now);
  }
  const ls: FrameRequest['lists'] = [];
  for (const l of lists) {
    const want = l.want();
    if (want) ls.push({ id: l.id, ...want });
  }
  dirty = false;
  inFlight = true;
  lastSent = now;
  const req: FrameRequest = { seq: perf.frames, charPx, views, lists: ls, bench: benchQueue.splice(0), sent: performance.timeOrigin + now };
  send({ t: 'frame', req });
  frameSent = sent;
}

function onFrameReply(r: FrameReply) {
  inFlight = false;
  answer = { r, roundTrip: performance.now() - lastSent, asked: frameSent };
}

function drawAnswer(r: FrameReply, roundTrip: number, asked: number) {
  perf.frames++;
  const t0 = performance.now();
  let anyMoving = false;
  for (const v of r.views) {
    const fj = (v.frame = JSON.parse(v.json) as FrameJson);
    if (fj.moving) anyMoving = true;
    for (const w of waves) if (w.id === v.id) w.draw(v.inst, fj);
  }
  // the state first: the lists' rows are laid out by the columns it gives
  // (not one older than the state asked for since: a recording opened would show as not open for a frame)
  if (r.state && asked > stateSent) takeState(JSON.parse(r.state));
  for (const l of r.lists) if (l.json !== null) for (const s of lists) if (s.id === l.id) s.rows(l.json);
  moving = anyMoving;
  setBusy(r.busy);
  perf.last = { worker: r.ms.worker, wasm: r.ms.wasm, roundTrip, draw: performance.now() - t0, shapes: perf.last.shapes };
  perf.mem = r.mem;
  perf.timings = r.timings;
  for (const f of frameHooks) f(r, roundTrip);
}

/** The tab in front's state `s` come in (with a frame, or asked for): kept; another recording in it gets the name its
 * tab was given last time. */
function takeState(s: State) {
  const x = frontTab();
  const was = stateOf(x);
  const langChanged = was?.lang !== s?.lang;
  let titleChanged = was?.doc?.title !== s?.doc?.title || !!was?.unsaved !== !!s?.unsaved;
  if (recordingKey(was) !== recordingKey(s) && recordingKey(s)) {
    const kept = tabNameOf(s);
    if (x && kept && x.name !== kept) {
      x.name = kept;
      titleChanged = true;
    }
  }
  setSt(s);
  if (s?.doc && unopenedTab === front) {
    unopenedTab = null;
    setUnopened(null);
  }
  if (langChanged) loadTexts(s);
  if (titleChanged) showTabs();
  checkClosing(s);
}

/** The tab in front's state asked of its worker now, and kept as its. */
export const frontStateNow = (): Promise<State> => tabStateNow(front);

/** Tab `key`'s state asked of its worker now, and kept: shown when it is in front, its title and its dot when behind. */
export async function tabStateNow(key: number): Promise<State> {
  const asked = requestTab<State>(key, { t: 'state', take: true });
  const at = sent;
  const s = await asked;
  if (key === front) {
    takeState(s);
    stateSent = Math.max(stateSent, at);
    return s;
  }
  const x = tabList.find((t) => t.key === key);
  if (x) {
    captured = Math.max(captured, Number(s?.captures) || 0);
    x.state = s;
    showTabs();
  }
  return s;
}

/** A tab behind changed by itself (its capture going on, or ended): its state looked at, twice a second at the most. */
function lookBehind(x: Tab) {
  if (x.looking) return;
  x.looking = true;
  setTimeout(() => {
    const done = () => void (x.looking = false);
    if (x.key === front || x.dead || !tabList.includes(x)) return done();
    // (what comes while it is asked is looked at again)
    done();
    tabStateNow(x.key).catch(() => {});
  }, 500);
}

async function loadTexts(s: State) {
  setTexts(await request<Record<string, string>>({ t: 'texts' }));
  document.documentElement.lang = s?.lang ?? 'en';
}

function onMessage(tab: Tab, e: MessageEvent) {
  const m = e.data as { t: string; id?: number; v?: unknown };
  if (m.t === 'ready') {
    tab.ready = true;
    tab.setReadyTab();
    if (tab.worker === worker) {
      setReady(true);
      loadTexts(tab.state);
    }
    return;
  }
  // what changed in its session, told to the scripts (events.ts)
  if (m.t === 'events') {
    const index = tabList.indexOf(tab);
    for (const ev of m.v as Record<string, unknown>[]) tell({ ...(ev as { kind: string }), tab: index, key: tab.key });
    return;
  }
  // its session changed by itself (the rules of automated actions): the tab in front drawn again
  if (m.t === 'changed') {
    if (tab.worker === worker) requestDraw();
    else lookBehind(tab);
    return;
  }
  if (m.t === 'session') {
    const s = m.v as { unit: string; text: string };
    keepSession(s.unit, s.text);
    return;
  }
  // a frame of a tab no longer in front is not drawn
  if (m.t === 'frame') return void (tab.worker === worker && onFrameReply(e.data as FrameReply));
  // what a job made, unasked (an export to save, a file to keep, a notice)
  if (m.t === 'delivery') {
    const o = m.v as Outcome;
    // a tab behind's said with its name (the status line, the browser's notification)
    const from = tab.worker === worker ? null : (tab.name ?? tab.state?.doc?.title ?? null);
    if (from && o.notice) o.notice = `${from}: ${o.notice}`;
    if (from && !o.ok && o.error) o.error = `${from}: ${o.error}`;
    if (o.notice) setNotice(o.notice);
    // a rule's notice by the browser too, and its sound (automation's Notify, Sound)
    if (o.note && o.notice) browserNotice(o.notice);
    if (o.sound) beep();
    took(o, tab.key);
    return;
  }
  if (m.t === 'res' && m.id !== undefined) {
    const f = pending.get(m.id);
    pending.delete(m.id);
    f?.res(m.v);
  }
}

measureChar();
requestAnimationFrame(tick);
