// The panels' dock (dockview-core, MIT): split, tabs, sizes, floating groups, several of a kind, a group popped out
// to a browser window of its own (dockview moves the elements; Solid's delegated events are on each panel's root, so they go with it),
// three layouts to start from and layouts saved by name (localStorage). A wave panel shows a view of the session and
// a list panel a list of it: a new one takes one not shown yet or asks the core for another (`AddView`, `AddList`).

import { createDockview, themeDark, themeLight, type DockviewApi, type IContentRenderer, type DockviewPanelApi } from 'dockview-core';
import { render } from '@solidjs/web';
import { createEffect, type Component } from 'solid-js';
import { WavePanel, viewForPanel } from './wave';
import { ListPanel, listForPanel } from './list';
import { TerminalPanel, termForPanel } from './terminal';
import * as A from './auto';
import * as P from './panels';
import * as T from './tools';
import { cmd, dark, st, stateNow, t } from './core';
import dockviewCss from 'virtual:dockview-css';
import { watchTouch } from './touch';

export let dockApi: DockviewApi | null = null;
let nextId = 0;

export const KINDS = ['wave', 'list', 'summary', 'measure', 'markers', 'channels', 'claims', 'search', 'jobs', 'info', 'decode', 'keys', 'capture', 'run', 'compare', 'perf', 'stats', 'periods', 'pattern', 'terminal', 'analysis', 'delays', 'spectrum', 'xy', 'persist', 'auto'] as const;
export type Kind = (typeof KINDS)[number];
const TITLE: Record<Kind, string> = {
  wave: 'panel.wave', list: 'panel.list', summary: 'panel.summary', measure: 'panel.measure', markers: 'panel.markers', channels: 'panel.channels',
  claims: 'panel.claims', search: 'panel.search', jobs: 'panel.jobs', info: 'panel.info', decode: 'panel.decode',
  keys: 'panel.keys', capture: 'panel.capture', run: 'panel.run', compare: 'panel.compare', perf: 'panel.perf',
  stats: 'panel.stats', periods: 'panel.periods', pattern: 'panel.pattern', delays: 'panel.delays', spectrum: 'panel.spectrum', xy: 'panel.xy', persist: 'panel.persist', auto: 'panel.auto',
  terminal: 'panel.terminal', analysis: 'panel.analysis_settings',
};

/** The panels one of which is enough, each one's content (a wave view, a list and a terminal are many). */
export type Single = Exclude<Kind, 'wave' | 'list' | 'terminal'>;
export const PANELS: Record<Single, Component> = {
  summary: P.SummaryPanel, measure: P.MeasurePanel, markers: P.MarkersPanel, channels: P.ChannelsPanel, claims: P.ClaimsPanel,
  search: P.SearchPanel, jobs: P.JobsPanel, info: P.RecordingPanel, decode: P.DecodePanel, keys: P.KeysPanel,
  capture: P.CapturePanel, run: P.RunPanel, compare: P.ComparePanel, perf: P.PerfPanel,
  stats: T.StatsPanel, periods: T.PeriodsPanel, pattern: T.PatternPanel, delays: T.DelaysPanel, spectrum: T.SpectrumPanel, xy: T.XyPanel, persist: T.PersistPanel, auto: A.AutoPanel, analysis: P.AnalysisPanel,
};

const kindOf = (id: string) => id.split('-')[0] as Kind;
const title = (k: Kind) => t(TITLE[k]);

function makePanel(name: string): IContentRenderer {
  const element = document.createElement('div');
  element.className = 'panel';
  let dispose: (() => void) | null = null;
  let closing: (() => void) | null = null;
  return {
    element,
    init(p) {
      const api = p.api as DockviewPanelApi;
      const params = (p.params ?? {}) as Record<string, number | undefined>;
      const kind = name as Kind;
      const mount = (f: () => unknown) => (dispose = render(f as () => never, element));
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
        const C = PANELS[kind as Single];
        mount(() => (
          <div class="pad">
            <C />
          </div>
        ));
      }
    },
    dispose() {
      dispose?.();
      if (!switching) closing?.();
    },
  };
}

/** Layouts being switched: the panels' views and lists are kept for the new ones. */
let switching = false;

export function popout(panelId: string) {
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

export function addPanel(kind: Kind, params: object = {}, position?: object) {
  if (!dockApi) return;
  const existing = dockApi.panels.find((p) => kindOf(p.id) === kind);
  if (existing && kind !== 'wave' && kind !== 'list' && kind !== 'terminal') return existing;
  nextId++;
  const id = `${kind}-${nextId}`;
  return dockApi.addPanel({
    id,
    component: kind,
    title: title(kind),
    params,
    ...(position ? { position } : {}),
  } as Parameters<DockviewApi['addPanel']>[0]);
}

/** A panel brought to the front (added beside the others when it is not there). */
export function showPanel(kind: Kind) {
  const p = dockApi?.panels.find((x) => kindOf(x.id) === kind) ?? addPanel(kind);
  p?.api.setActive();
  return p;
}

export const PRESETS = ['standard', 'list', 'two'] as const;

export function presetLayout(kind: string) {
  const api = dockApi!;
  switching = true;
  api.clear();
  switching = false;
  nextId = 0;
  const w = api.width || window.innerWidth;
  const h = api.height || window.innerHeight;
  const side = (ref: { group: unknown }, kinds: Kind[]) => kinds.forEach((k) => addPanel(k, {}, { referenceGroup: ref.group }));
  if (kind === 'list') {
    const wave = addPanel('wave')!;
    const list = addPanel('list', {}, { referencePanel: wave.id, direction: 'below' })!;
    const rest = addPanel('measure', {}, { referencePanel: list.id, direction: 'right' })!;
    side(rest, ['summary', 'markers', 'search', 'claims', 'channels', 'info', 'decode', 'analysis', 'jobs', 'keys', 'run', 'compare', 'capture', 'perf']);
    rest.group.api.setSize({ width: w * 0.36 });
    wave.group.api.setSize({ height: h * 0.5 });
    rest.api.setActive();
  } else if (kind === 'two') {
    const w1 = addPanel('wave')!;
    const w2 = addPanel('wave', {}, { referencePanel: w1.id, direction: 'below' })!;
    const list = addPanel('list', {}, { referencePanel: w1.id, direction: 'right' })!;
    side(list, ['search', 'measure', 'markers']);
    // the summary under the list: both seen once a recording is opened
    addPanel('summary', {}, { referencePanel: list.id, direction: 'below' });
    list.group.api.setSize({ width: w * 0.3 });
    w1.group.api.setSize({ height: h * 0.45 });
    list.api.setActive();
    void w2;
  } else {
    const wave = addPanel('wave')!;
    const list = addPanel('list', {}, { referencePanel: wave.id, direction: 'right' })!;
    side(list, ['search', 'claims']);
    const m = addPanel('measure', {}, { referencePanel: list.id, direction: 'below' })!;
    side(m, ['summary', 'markers', 'channels', 'info', 'decode', 'analysis', 'jobs', 'keys', 'run', 'compare', 'capture', 'perf']);
    list.group.api.setSize({ width: w * 0.34 });
    m.group.api.setSize({ height: h * 0.42 });
    list.api.setActive();
    m.api.setActive();
  }
}

const KEY = 'wireskein-web-layouts';
export function savedLayouts(): Record<string, string> {
  try {
    return JSON.parse(localStorage.getItem(KEY) ?? '{}');
  } catch {
    return {};
  }
}
export function saveLayout(name: string) {
  if (!dockApi) return;
  const all = savedLayouts();
  all[name] = JSON.stringify(dockApi.toJSON());
  try {
    localStorage.setItem(KEY, JSON.stringify(all));
  } catch {
    /* storage refused: the layout is not kept */
  }
}
export function deleteSaved(name: string) {
  const all = savedLayouts();
  delete all[name];
  try {
    localStorage.setItem(KEY, JSON.stringify(all));
  } catch {
    /* storage refused */
  }
}
export function loadLayout(name: string): boolean {
  const j = savedLayouts()[name];
  if (!j || !dockApi) return false;
  switching = true;
  dockApi.fromJSON(JSON.parse(j));
  switching = false;
  nextId = Math.max(0, ...dockApi.panels.map((p) => Number(p.id.split('-')[1] ?? 0))) + 1;
  return true;
}

export function mountDock(el: HTMLElement, layout: string) {
  const style = document.createElement('style');
  style.textContent = dockviewCss;
  document.head.prepend(style);
  dockApi = createDockview(el, {
    createComponent: (o) => makePanel(o.name),
    theme: dark() ? themeDark : themeLight,
    popoutUrl: './popout.html',
  });
  createEffect(dark, (d) => dockApi!.updateOptions({ theme: d ? themeDark : themeLight }));
  // the tabs' titles in the session's language
  createEffect(
    () => t('panel.wave'),
    () => {
      for (const p of dockApi!.panels) p.api.setTitle(title(kindOf(p.id)));
    },
  );
  if (!loadLayout(layout)) presetLayout(PRESETS.includes(layout as never) ? layout : 'standard');
  // what the panels ask of the dock: a panel brought forward, a terminal of a source in a panel of its own
  P.hooks.showPanel = (k) => void showPanel(k as Kind);
  P.hooks.openTerminal = async (source) => {
    await cmd({ AddTerminal: { source } });
    const s = await stateNow();
    const term = Math.max(...s.terminals.map((x: { id: number }) => x.id));
    addPanel('terminal', { term })?.api.setActive();
  };
  return dockApi;
}
