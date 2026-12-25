// What the screen shows, apart from how it draws it: the arrangement docs/design.md §6 has, the same as the desktop
// app's (crates/wireskein-gui shell.rs). The ribbon's tab, whether its band is folded, which of the lists below is in
// front and whether they are folded are the core's (`state.screen`, changed by `Screen` commands: the same on the
// desktop); where a panel is, too (`state.places`: the core's `ribbon::place_of`). A tab's `Shell` keeps what is this
// frontend's alone: the settings open, the panel dropped below the band, the band dropped for the moment, the sheet
// open on a phone. The tools opened below are the core's too (`state.screen.tools`): one closed stays closed until
// its button is pressed again, whatever this page does meanwhile. How large the parts are, the theme, the language and whether the
// arrangement is fixed are every tab's, kept in this browser. `showPanel` brings any panel forward wherever it
// belongs, in the fixed arrangement or in the dock of the user's own (dock.tsx, `setDock`).

import { createSignal } from 'solid-js';
import { activeKey, cmd, setDark, shareWithNewTabs, st, stateNow, tabKeyAt } from './core';

/** The ribbon's tabs (the core's `ribbon::RibbonTab`). */
export const RTABS = ['capture', 'analysis', 'tools', 'view'] as const;
export type RTab = (typeof RTABS)[number];

/** The settings' pages that mean something in a browser (the desktop app has the sigrok-cli programs, the automation
 * API and the file types too). */
export const PAGES = ['general', 'analysis', 'keys', 'dev', 'about'] as const;
export type Page = (typeof PAGES)[number];

/** The panels, by the names the core and the automation API have for them ("claims": the buses' table). */
export const KINDS = ['wave', 'list', 'summary', 'measure', 'markers', 'channels', 'claims', 'search', 'jobs', 'info', 'decode', 'keys', 'capture', 'run', 'compare', 'perf', 'stats', 'periods', 'pattern', 'terminal', 'analysis', 'delays', 'spectrum', 'xy', 'persist', 'auto', 'detail', 'tools', 'drafts'] as const;
export type Kind = (typeof KINDS)[number];
export const TITLE: Record<Kind, string> = {
  wave: 'panel.wave', list: 'bottom.list', summary: 'side.results', measure: 'panel.measure', markers: 'panel.markers', channels: 'bottom.channels',
  claims: 'bottom.buses', search: 'side.find', jobs: 'panel.jobs', info: 'panel.info', decode: 'panel.decode',
  keys: 'panel.keys', capture: 'side.capture', run: 'panel.run', compare: 'panel.compare', perf: 'panel.perf',
  stats: 'panel.stats', periods: 'panel.periods', pattern: 'panel.pattern', delays: 'panel.delays', spectrum: 'panel.spectrum', xy: 'panel.xy', persist: 'panel.persist', auto: 'panel.auto',
  terminal: 'bottom.text', analysis: 'panel.analysis_settings', detail: 'panel.detail', tools: 'side.measure', drafts: 'panel.drafts',
};

/** Where a panel is in the fixed arrangement (the core's `ribbon::Place`, as the state gives it for every kind). */
export type Place =
  | { at: 'middle' }
  | { at: 'drop'; of: RTab }
  | { at: 'under' }
  | { at: 'detail' }
  | { at: 'settings'; of: string }
  | { at: 'jobs' };
export const place = (k: Kind): Place => (st()?.places?.[k] as Place | undefined) ?? { at: 'under' };

/** The core's part of the screen (`ribbon::Screen`). `bottom`: 'results', 'channels', 'buses', 'text' or a tool. */
export type Bottom = 'results' | 'channels' | 'buses' | 'text' | { tool: string };
export interface CoreScreen {
  tab: RTab;
  folded: boolean;
  bottom: Bottom;
  bottom_open: boolean;
  /** the tools opened among the lists below, by their panels' names, in the order opened (`Screen::tools`) */
  tools: string[];
  /** the card of the channels chosen is open at their lane's label (`chancard`) */
  card: boolean;
}
const FIRST: CoreScreen = { tab: 'capture', folded: true, bottom: 'results', bottom_open: true, tools: [], card: false };
/** Whether the lists below are unfolded now (with nothing open only once asked for: `Session::lists_open`). */
export const listsOpen = (): boolean => (st()?.lists_open as boolean | undefined) ?? false;
export const coreScreen = (): CoreScreen => (st()?.screen as CoreScreen | undefined) ?? FIRST;
/** The room at the right of the ribbon's tabs is enough for the line of results (the core's `LINE_BESIDE_TABS`; set by
 * the ribbon, which measures it): it stands there, else in a row of its own. */
export const [lineBeside, setLineBeside] = createSignal(false);
/** A change of the core's part (`Command::Screen`). */
export const screenCmd = (c: { Tab: RTab } | { Press: RTab } | { Show: RTab } | { Fold: boolean } | { Bottom: Bottom } | { BottomOpen: boolean } | { ListsOpen: boolean } | { CloseTool: string } | { Card: boolean }) => cmd({ Screen: c } as never);
/** The tools opened among the lists below (the core's `screen.tools`), those this page has a panel for. */
export const openTools = (): Kind[] => (coreScreen().tools ?? []).filter((k): k is Kind => KINDS.includes(k as Kind) && place(k as Kind).at === 'under' && k !== 'channels' && k !== 'claims' && k !== 'list' && k !== 'terminal');
/** The list below a panel there is, as the core names it (`ribbon::bottom_of`). */
export const bottomOf = (k: string): Bottom =>
  k.startsWith('list') ? 'results' : k === 'channels' ? 'channels' : k === 'claims' ? 'buses' : k.startsWith('terminal') ? 'text' : { tool: k };

/** What a tab's screen shows beyond the core's part. What is under the waveform: `list-ID`, `terminal-ID`, a
 * panel's kind; null: the first there is. */
export interface Shell {
  settings: Page | null;
  under: string | null;
  /** the panel dropped below the band from a group, over the waveform, until closed; where along the band */
  drop: Kind | null;
  drop_x: number;
  /** the band, folded, dropped for the moment by a tab pressed */
  /** what is chosen shown at the right of the lists; `detail_always`: for the recording and a channel too */
  detail_open: boolean;
  detail_always: boolean;
  jobs: boolean;
  /** a phone's sheet from below: the group of the band opened from its button (its id) */
  sheet: string | null;
}
const newShell = (): Shell => ({ settings: null, under: null, drop: null, drop_x: 0, detail_open: true, detail_always: false, jobs: false, sheet: null });

/** How large the parts are: CSS px, and the share of the height for what is under the waveform - one share whatever
 * is in front there (a list, a table, a tool), so opening or changing a tab never moves the waveform: the height is
 * the one set by a drag of the edge, or the first, and what is in front scrolls inside it. (A tool had a share of
 * its own, taller: every tool opened or left made the waveform jump.) */
export interface Sizes {
  detail: number;
  list: number;
}
export const SIZES: Sizes = { detail: 300, list: 0.31 };

export type Theme = 'dark' | 'light' | 'system';

// ------------------------------------------------------------------------------------------------ kept in this browser

interface Kept {
  fixed?: boolean;
  sizes?: Partial<Sizes>;
  theme?: Theme;
  /** the language chosen in the settings, by its code ("ja"; "Ja" as it was kept before is read too) */
  lang?: string;
  dev?: boolean;
  /** the ribbon's band left open (folded at first) */
  band?: boolean;
  /** the dock as it was left (dockview's JSON) */
  dock?: unknown;
}
const KEEP = 'wireskein.screen';
const kept: Kept = (() => {
  try {
    const v = JSON.parse(localStorage.getItem(KEEP) ?? '{}');
    return v && typeof v === 'object' && !Array.isArray(v) ? v : {};
  } catch {
    return {};
  }
})();
export function keep(k: Partial<Kept>) {
  Object.assign(kept, k);
  try {
    localStorage.setItem(KEEP, JSON.stringify(kept));
  } catch {
    // no storage here (a private window): it lasts while the page is open
  }
}
export const keptLang = () => (typeof kept.lang === 'string' && kept.lang ? kept.lang : null);
export const keptDock = () => kept.dock;

const num = (v: unknown, def: number, lo: number, hi: number) => (typeof v === 'number' && Number.isFinite(v) ? Math.min(hi, Math.max(lo, v)) : def);
const sizesOf = (v: Partial<Sizes> | undefined): Sizes => ({
  detail: num(v?.detail, SIZES.detail, 230, 640),
  list: num(v?.list, SIZES.list, 0.1, 0.85),
});
const [sizesNow, setSizesNow] = createSignal<Sizes>(sizesOf(kept.sizes));
export const sizes = sizesNow;
export function setSizes(s: Partial<Sizes>) {
  const v = sizesOf({ ...kept.sizes, ...s });
  setSizesNow(v);
  keep({ sizes: v });
}

const systemDark = matchMedia('(prefers-color-scheme: dark)');
const [themeNow, setThemeNow] = createSignal<Theme>(
  new URLSearchParams(location.search).get('light') === '1' ? 'light' : kept.theme === 'light' || kept.theme === 'system' ? kept.theme : 'dark',
);
export const theme = themeNow;
let themeIs: Theme = 'dark';
const applyTheme = (x: Theme) => {
  themeIs = x;
  setDark(x === 'system' ? systemDark.matches : x === 'dark');
};
export function setTheme(x: Theme) {
  setThemeNow(x);
  keep({ theme: x });
  applyTheme(x);
}
systemDark.addEventListener('change', () => themeIs === 'system' && applyTheme('system'));
/** The theme kept put in place (at the start). */
export const startTheme = (x: Theme) => applyTheme(x);

export function setLang(l: string) {
  keep({ lang: l });
  return cmd({ SetLang: l });
}

const [devNow, setDevNow] = createSignal(!!kept.dev);
/** Frame times in the status line. */
export const dev = devNow;
export function setDev(on: boolean) {
  setDevNow(on);
  keep({ dev: on });
}

/** The ribbon's band open or folded, kept: the next time the page is opened, and in the tabs made from now on. */
function keepBand(open: boolean) {
  keep({ band: open });
  shareWithNewTabs('Screen', { Screen: { Fold: !open } } as never);
}
/** The band as it was left, put in place (at the start). */
export async function startBand() {
  if (kept.band !== true) return;
  keepBand(true);
  await screenCmd({ Fold: false });
}
/** The band folded or unfolded by its button or by a tab's name pressed: kept so. (What the app unfolds by itself,
 * to show something in the band, is not kept.) */
export async function bandCmd(c: { Press: RTab } | { Fold: boolean }) {
  await screenCmd(c);
  const now = (await stateNow())?.screen as CoreScreen | undefined;
  if (now) keepBand(!now.folded);
}

// ------------------------------------------------------------------------------------------------ the window's size

/** Under this width: a phone's screen (every group of the band a button that opens a sheet from below, the lists
 * below folded to their head or open under the waveform, what is chosen one of them). */
const NARROW = 760;
const [winW, setWinW] = createSignal(window.innerWidth);
window.addEventListener('resize', () => setWinW(window.innerWidth));
export const phone = () => winW() < NARROW;

// ------------------------------------------------------------------------------------------------ a tab's screen

const shells = new Map<number, Shell>();
const [changed, setChanged] = createSignal(0);
const shellOf = (key: number) => {
  let s = shells.get(key);
  if (!s) shells.set(key, (s = newShell()));
  return s;
};
/** The screen of the tab in front (read where it is drawn: it follows every change). */
export const shell = () => (changed(), shellOf(activeKey()));
/** Changes the screen of the tab in front. */
export function change(f: (s: Shell) => void) {
  f(shellOf(tabKeyAt() ?? 0));
  setChanged((n) => n + 1);
}

// ------------------------------------------------------------------------------------------------ fixed, or a dock

/** What the dock does for `showPanel` while it is there (dock.tsx). */
export interface Dock {
  show: (k: Kind) => void;
  terminal: (id: number) => void;
  has: (k: Kind) => boolean;
  detachList: () => void;
}
let dock: Dock | null = null;
export const setDock = (d: Dock | null) => void (dock = d);
/** The kinds in front in the dock (a band's item of a panel shown is marked). */
export const [dockFront, setDockFront] = createSignal<Kind[]>([]);

const [fixedNow, setFixedNow] = createSignal(kept.fixed !== false);
export const fixed = fixedNow;
let isFixed = kept.fixed !== false;
export function setFixed(on: boolean, keepIt = true) {
  isFixed = on;
  setFixedNow(on);
  if (keepIt) keep({ fixed: on });
}

/** A panel brought forward, where it belongs in the arrangement there is (shell.rs `show_in`). `x`: where along
 * the band the group it drops from is (a panel that drops). */
export function showPanel(k: Kind | string, x?: number) {
  const kind = k as Kind;
  if (!KINDS.includes(kind)) return;
  const p = place(kind);
  if (p.at === 'settings') return change((s) => (s.settings = PAGES.includes(p.of as Page) ? (p.of as Page) : 'general'));
  if (!isFixed) {
    change((s) => (s.settings = null));
    return dock?.show(kind);
  }
  change((s) => {
    s.settings = null;
    switch (p.at) {
      case 'drop':
        s.drop = kind;
        if (x !== undefined) s.drop_x = x;
        s.sheet = null;
        break;
      case 'under':
        if (kind === 'list') s.under = null;
        else if (kind === 'terminal') s.under = (st()?.terminals ?? []).length ? `terminal-${st().terminals[0].id}` : null;
        // (a tool is opened by the core: `Screen: { Bottom: { tool } }` below)
        else s.under = kind;
        s.sheet = null;
        break;
      case 'detail':
        s.detail_open = s.detail_always = true;
        s.sheet = null;
        break;
      case 'jobs':
        s.jobs = true;
        break;
    }
  });
  // (a band folded is unfolded for it: nothing drops from a band that is not there)
  if (p.at === 'drop' && (coreScreen().tab !== p.of || coreScreen().folded)) void screenCmd({ Show: p.of as RTab });
  if (p.at === 'under' || p.at === 'detail') {
    // (on a phone's screen what is chosen is one of the lists)
    if (p.at === 'under' || window.innerWidth < NARROW) void screenCmd({ Bottom: bottomOf(p.at === 'detail' ? 'detail' : kind) });
    if (!listsOpen()) void screenCmd({ ListsOpen: true });
  }
  if (kind === 'info') void cmd({ Choose: 'Recording' });
}

/** Whether a panel is one that can be seen now, in front in its place (shell.rs `shown`). */
export function panelShown(kind: Kind): boolean {
  const s = shell();
  const p = place(kind);
  if (s.settings) return p.at === 'settings' && s.settings === p.of;
  if (!isFixed) return dockFront().includes(kind);
  const c = coreScreen();
  switch (p.at) {
    case 'drop':
      return s.drop === kind && c.tab === p.of && !c.folded;
    case 'under':
      return listsOpen() && openTools().includes(kind) && typeof c.bottom === 'object' && c.bottom.tool === kind;
    case 'jobs':
      return s.jobs;
    default:
      return false;
  }
}

export const showSettings = (page: Page = 'general') => change((s) => (s.settings = page));

/** A terminal made (of a source, or the first there is) and brought forward. */
export async function openTerminal(source: unknown) {
  await cmd({ AddTerminal: { source } });
  const s = await stateNow();
  const id = Math.max(...s.terminals.map((x: { id: number }) => x.id));
  if (!isFixed) return dock?.terminal(id);
  change((x) => {
    x.settings = null;
    x.under = `terminal-${id}`;
  });
  void screenCmd({ Bottom: 'text' });
  if (!listsOpen()) void screenCmd({ ListsOpen: true });
}

/** The list in front of another window's ways (main.tsx asks; shell.tsx or the dock does it). */
let detach: (() => void) | null = null;
export const onDetachList = (f: (() => void) | null) => void (detach = f);
export const detachList = () => (isFixed ? detach?.() : dock?.detachList());

/** Whether the results' list comes forward by itself for a recording opened (in a dock: only where one is there). */
export const bringsResults = () => isFixed || !!dock?.has('list');

/** The optional part of the capture side to be unfolded (the results' "Set conditions"). */
export const [unfoldOptional, setUnfoldOptional] = createSignal(false);

/** Each command's first key ("Ctrl+O"), for the menus. */
export const [keyNames, setKeyNames] = createSignal<Record<string, string>>({});

/** The arrangement as it is kept by a name, while it is fixed. */
export const fixedKept = () => {
  const s = shellOf(tabKeyAt() ?? 0);
  return { fixed: { screen: coreScreen(), detail_open: s.detail_open }, sizes: { ...sizesOf(kept.sizes) } };
};
/** One kept so put in place again (what it does not say, or says wrongly, as at first; one kept by the arrangement
 * before this one, with its bar on the left, gives its sizes and what was folded). */
export function fixedAgain(v: { fixed?: { screen?: Partial<CoreScreen>; under_open?: boolean; detail_open?: boolean }; sizes?: Partial<Sizes> }) {
  const f = v.fixed ?? {};
  setFixed(true);
  setSizes(sizesOf(v.sizes));
  change((s) => {
    s.detail_open = f.detail_open !== false;
    s.drop = null;
  });
  const c = f.screen ?? {};
  if (RTABS.includes(c.tab as RTab)) void screenCmd({ Tab: c.tab as RTab });
  void bandCmd({ Fold: c.folded !== false });
  void screenCmd({ BottomOpen: (c.bottom_open ?? f.under_open) !== false });
}

/** An arrangement of the app's (app.rs `preset`): the sizes and the views it needs. */
export async function preset(kind: string) {
  setSizes({ list: kind === 'list' ? 0.55 : SIZES.list });
  const views: { id: number; focus: boolean }[] = (await stateNow())?.views ?? [];
  if (kind === 'two' && views.length < 2) {
    await cmd('AddView');
    await cmd({ FocusView: views.find((v) => v.focus)?.id ?? views[0]?.id ?? 1 });
  } else if (kind !== 'two') for (const v of views.slice(1).reverse()) await cmd({ CloseView: v.id });
}

/** The first arrangement again. */
export async function resetScreen() {
  setFixed(true);
  setSizes(SIZES);
  change((s) => {
    const settings = s.settings;
    Object.assign(s, newShell(), { settings });
  });
  for (const k of [...openTools()]) await screenCmd({ CloseTool: k });
  await bandCmd({ Fold: true });
  await screenCmd({ Bottom: 'results' });
  await preset('standard');
}
