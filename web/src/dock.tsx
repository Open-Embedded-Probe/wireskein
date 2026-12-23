// The arrangement of the user's own ("Fixed arrangement" off): the panels in a dock (dockview-core, MIT) - split,
// tabs, sizes, floating groups, several of a kind, a group popped out to a browser window of its own (dockview moves
// the elements; Solid's delegated events are on each panel's root, so they go with it). It begins as the fixed
// arrangement is, so nothing jumps, and is kept in this browser as it is left. The arrangements kept by a name are
// here too: a dock's (dockview's JSON, those of the versions before included) or a fixed one's sizes and what is folded. A wave
// panel shows a view of the session and a list panel a list of it: a new one takes one not shown yet or asks the core
// for another (`AddView`, `AddList`).

import { createDockview, themeDark, themeLight, type DockviewApi, type IContentRenderer, type DockviewPanelApi } from 'dockview-core';
import { render } from '@solidjs/web';
import { createEffect, createSignal, getOwner, onSettled, runWithOwner } from 'solid-js';
import { WavePanel, viewForPanel, viewShown } from './wave';
import { ListPanel, listForPanel, listShown } from './list';
import { TerminalPanel, termForPanel } from './terminal';
import { cmd, dark, st, t } from './core';
import { PANELS, type Single } from './kinds';
import { KINDS, TITLE, coreScreen, fixed, fixedAgain, fixedKept, keep, keptDock, openTools, preset, setDock, setDockFront, setFixed, shell, sizes, type Kind } from './screen';
import dockviewCss from 'virtual:dockview-css';
import { watchTouch } from './touch';

let dockApi: DockviewApi | null = null;
let nextId = 0;

const kindOf = (id: string) => id.split('-')[0] as Kind;
const title = (k: Kind) => t(TITLE[k] ?? k);

function makePanel(name: string): IContentRenderer {
  const element = document.createElement('div');
  element.className = 'panel';
  let dispose: (() => void) | null = null;
  let closing: (() => void) | null = null;
  let gone = false;
  return {
    element,
    init(p) {
      const api = p.api as DockviewPanelApi;
      const params = (p.params ?? {}) as Record<string, number | undefined>;
      const kind = name as Kind;
      const mount = (f: () => unknown) => void (gone || (dispose = render(f as () => never, element)));
      if (kind === 'wave') {
        viewForPanel(params.view ?? null).then((view) => {
          api.updateParameters({ view });
          closing = () => {
            if ((st()?.views?.length ?? 1) > 1) cmd({ CloseView: view });
          };
          mount(() => <WavePanel view={view} onClose={() => api.close()} />);
        });
      } else if (kind === 'list') {
        listForPanel(params.list ?? null).then((list) => {
          api.updateParameters({ list });
          closing = () => {
            if ((st()?.lists?.length ?? 1) > 1) cmd({ CloseList: list });
          };
          mount(() => <ListPanel list={list} onDetach={() => popout(api.id)} />);
        });
      } else if (kind === 'terminal') {
        termForPanel(params.term ?? null).then((term) => {
          api.updateParameters({ term });
          closing = () => cmd({ CloseTerminal: term });
          mount(() => <TerminalPanel term={term} />);
        });
      } else {
        // (a kind of another version's: an empty panel, to be closed)
        const C = PANELS[kind as Single];
        if (C)
          mount(() => (
            <div class="pad">
              <C />
            </div>
          ));
      }
    },
    dispose() {
      gone = true;
      dispose?.();
      if (!switching) closing?.();
    },
  };
}

/** Layouts being switched: the panels' views and lists are kept for the new ones. */
let switching = false;

function popout(panelId: string) {
  const p = dockApi?.getPanel(panelId);
  if (!p || !dockApi) return;
  dockApi.addPopoutGroup(p, {
    popoutUrl: './popout.html',
    position: { left: window.screenX + window.outerWidth - 40, top: window.screenY + 40, width: 640, height: 760 },
    onDidOpen: (e) => {
      e.window.document.documentElement.dataset.theme = dark() ? 'dark' : 'light';
      for (const s of document.querySelectorAll('style')) e.window.document.head.appendChild(s.cloneNode(true));
      e.window.document.title = title(kindOf(panelId));
      watchTouch(e.window);
    },
  });
}

function addPanel(kind: Kind, params: object = {}, position?: object) {
  if (!dockApi) return;
  const existing = dockApi.panels.find((p) => kindOf(p.id) === kind);
  if (existing && kind !== 'wave' && kind !== 'list' && kind !== 'terminal') return existing;
  nextId++;
  return dockApi.addPanel({
    id: `${kind}-${nextId}`,
    component: kind,
    title: title(kind),
    params,
    ...(position ? { position } : {}),
  } as Parameters<DockviewApi['addPanel']>[0]);
}

/** The dock that shows what the fixed arrangement does (shell.rs `to_dock`): the panels that drop from the band in
 * one group at the left, the waveforms, what is under them, the details. */
function asFixed() {
  const api = dockApi!;
  switching = true;
  api.clear();
  switching = false;
  nextId = 0;
  const w = Math.max(600, api.width || window.innerWidth);
  const h = api.height || window.innerHeight;
  const sh = shell();
  const z = sizes();
  const ids = (k: string) => ((st()?.[k] ?? []) as { id: number }[]).map((x) => x.id);
  const views = ids('views');
  const first = addPanel('wave', { view: views[0] ?? 1 })!;
  const detail = addPanel('detail', {}, { referencePanel: first.id, direction: 'right' })!;
  const kinds: Kind[] = ['capture', 'summary', 'search', 'tools'];
  if (sh.drop && !kinds.includes(sh.drop)) kinds.push(sh.drop);
  const tab = coreScreen().tab;
  const front = sh.drop ?? (tab === 'capture' ? 'capture' : tab === 'tools' ? 'tools' : 'summary');
  const side = addPanel(kinds[0], {}, { referencePanel: first.id, direction: 'left' })!;
  for (const k of kinds.slice(1)) addPanel(k, {}, { referenceGroup: side.group });
  const lists = ids('lists');
  const under = addPanel('list', { list: lists[0] ?? 1 }, { referencePanel: first.id, direction: 'below' })!;
  for (const l of lists.slice(1)) addPanel('list', { list: l }, { referenceGroup: under.group });
  for (const k of ['channels', 'claims'] as const) addPanel(k, {}, { referenceGroup: under.group });
  for (const x of ids('terminals')) addPanel('terminal', { term: x }, { referenceGroup: under.group });
  for (const k of openTools()) addPanel(k, {}, { referenceGroup: under.group });
  let last = first;
  for (const v of views.slice(1)) last = addPanel('wave', { view: v }, { referencePanel: last.id, direction: 'below' })!;
  side.group.api.setSize({ width: Math.min(SIDE_W, w * 0.5) });
  detail.group.api.setSize({ width: Math.min(z.detail, w * 0.4) });
  under.group.api.setSize({ height: h * Math.min(0.7, Math.max(0.15, z.list)) });
  // in front under the waveform what is in front in the fixed arrangement
  const b = coreScreen().bottom;
  const bottom = typeof b === 'object' ? b.tool : b === 'channels' ? 'channels' : b === 'buses' ? 'claims' : b === 'text' ? 'terminal' : 'list';
  (api.panels.find((p) => kindOf(p.id) === bottom) ?? under).api.setActive();
  api.panels.find((p) => kindOf(p.id) === front)?.api.setActive();
}
/** The group at the left as the dock begins: CSS px. */
const SIDE_W = 334;

// ------------------------------------------------------------------------------------------------ kept by a name

const KEY = 'wireskein-web-layouts';
function savedLayouts(): Record<string, string> {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? '{}');
    return v && typeof v === 'object' && !Array.isArray(v) ? v : {};
  } catch {
    return {};
  }
}
const [names, setNames] = createSignal(Object.keys(savedLayouts()));
export const layoutNames = names;
function store(all: Record<string, string>) {
  try {
    localStorage.setItem(KEY, JSON.stringify(all));
  } catch {
    /* storage refused: the layout is not kept */
  }
  setNames(Object.keys(all));
}
/** The arrangement as it is kept by a name (asked for). */
export function keepArrangement() {
  const name = prompt(t('ui.keep_layout'))?.trim();
  if (name) saveLayout(name);
}
function saveLayout(name: string) {
  store({ ...savedLayouts(), [name]: JSON.stringify(dockApi ? dockApi.toJSON() : fixedKept()) });
}
export function deleteSaved(name: string) {
  const all = savedLayouts();
  delete all[name];
  store(all);
}

/** What the dock shows once it is there: one kept by a name, or (null) as the screen is. */
let wanted: unknown = null;

/** dockview's JSON put in the dock; false (the dock as the fixed arrangement is) when it cannot be read. */
function putIn(j: unknown): boolean {
  if (!dockApi) return false;
  switching = true;
  try {
    dockApi.fromJSON(j as never);
    nextId = Math.max(0, ...dockApi.panels.map((p) => Number(p.id.split('-')[1] ?? 0) || 0)) + 1;
    if (dockApi.panels.length) return true;
  } catch (e) {
    console.warn('arrangement not read:', e);
  } finally {
    switching = false;
  }
  asFixed();
  return false;
}

/** An arrangement put in place: one of the app's ("standard", "list", "two"), or one kept by a name. */
export async function arrange(name: string): Promise<void> {
  const text = savedLayouts()[name];
  if (text === undefined) {
    if (!PRESETS.includes(name as never)) return;
    await preset(name);
    if (dockApi) asFixed();
    return;
  }
  let v: Record<string, unknown>;
  try {
    v = JSON.parse(text);
  } catch {
    return;
  }
  if (v && typeof v === 'object' && 'fixed' in v) return fixedAgain(v as never);
  if (dockApi) return void putIn(v);
  wanted = v;
  setFixed(false);
}
export const PRESETS = ['standard', 'list', 'two'] as const;

// ------------------------------------------------------------------------------------------------ the dock

let styled = false;
let opened = false;

export function DockArea() {
  let el!: HTMLDivElement;
  const owner = getOwner();
  onSettled(() => {
    if (!styled) {
      const style = document.createElement('style');
      style.textContent = dockviewCss;
      document.head.prepend(style);
      styled = true;
    }
    const api = createDockview(el, {
      createComponent: (o) => makePanel(o.name),
      theme: dark() ? themeDark : themeLight,
      popoutUrl: './popout.html',
    });
    dockApi = api;
    api.layout(el.clientWidth, el.clientHeight);
    // one kept by a name; when the page opens so, as it was left; else as the screen is
    const j = wanted ?? (opened ? null : keptDock());
    wanted = null;
    opened = true;
    if (j) putIn(j);
    else asFixed();
    const front = () => setDockFront(api.groups.map((g) => g.activePanel && kindOf(g.activePanel.id)).filter((k): k is Kind => !!k && KINDS.includes(k)));
    front();
    let timer = 0;
    const later = () => {
      if (switching) return;
      front();
      clearTimeout(timer);
      timer = window.setTimeout(() => dockApi === api && keep({ dock: api.toJSON() }), 500);
    };
    const subs = [api.onDidLayoutChange(later), api.onDidActivePanelChange(later)];
    const show = (kind: Kind) => (api.panels.find((x) => kindOf(x.id) === kind) ?? addPanel(kind))?.api.setActive();
    setDock({
      show,
      terminal: (term) => addPanel('terminal', { term })?.api.setActive(),
      has: (k) => api.panels.some((p) => kindOf(p.id) === k),
      detachList: () => {
        const p = api.panels.find((x) => kindOf(x.id) === 'list');
        if (p) popout(p.id);
      },
    });
    runWithOwner(owner, () => {
      createEffect(dark, (d) => api.updateOptions({ theme: d ? themeDark : themeLight }));
      // the tabs' titles in the session's language
      createEffect(
        () => t('panel.wave'),
        () => {
          for (const p of api.panels) p.api.setTitle(title(kindOf(p.id)));
        },
      );
      // a view or a list added by a command (the menu, a key): a panel for it (once a panel asking for one has it)
      createEffect(
        () => JSON.stringify([(st()?.views ?? []).map((v: { id: number }) => v.id), (st()?.lists ?? []).map((l: { id: number }) => l.id)]),
        (ids) =>
          void setTimeout(() => {
            if (dockApi !== api) return;
            const [views, lists] = JSON.parse(ids) as [number[], number[]];
            const have = (k: string, id: number) => (st()?.[k] ?? []).some((x: { id: number }) => x.id === id);
            for (const v of views) if (!viewShown(v) && have('views', v)) addPanel('wave', { view: v }, place('wave'));
            for (const l of lists) if (!listShown(l) && have('lists', l)) addPanel('list', { list: l });
          }, 400),
      );
    });
    const place = (kind: Kind) => {
      const p = api.panels.filter((x) => kindOf(x.id) === kind).pop();
      return p ? { referencePanel: p.id, direction: 'below' } : undefined;
    };
    return () => {
      clearTimeout(timer);
      for (const s of subs) s.dispose();
      setDock(null);
      setDockFront([]);
      // the dock left is kept by a name of its own to come back to
      saveLayout(t('arrange.moved'));
      switching = true;
      api.dispose();
      switching = false;
      if (dockApi === api) dockApi = null;
    };
  });
  return <div class="dock" ref={el} data-fixed={fixed() ? 'true' : 'false'} />;
}
/** The page opened with the arrangement fixed: a dock made later begins as the screen is. */
export const openedFixed = () => void (opened = true);
