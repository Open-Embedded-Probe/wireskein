// The line at the top (docs/design.md §6), as the desktop app's (crates/wireskein-gui topbar.rs): "Menu" (every menu
// under it; a command is in one menu, under a small head of what it is for; the palette has them all), the recordings'
// tabs in what is left, and at the right what the next capture takes in a few words (as many of its parts as there is
// room for, the device first; pressed: the Capture tab), "Capture" (while it captures, "Stop") and the settings. A menu
// within a menu unfolds in its place (a finger opens it as a pointer does).

import { For, Show, createSignal } from 'solid-js';
import { cmd, runId, st, t } from './core';
import { deleteSaved, keepArrangement, arrange, layoutNames } from './dock';
import { openRecent, reloadFront } from './files';
import { recentFiles } from './recent';
import { Icon } from './look';
import { Pop, closePop, popIsOpen, togglePop } from './pop';
import { captureNow } from './ribbon';
import { blocked } from './start';
import { change, detachList, fixed, keyNames, openTerminal, resetScreen, screenCmd, setFixed, shell, showPanel, showSettings, type Kind } from './screen';

type Entry =
  | { sep: true }
  | { head: string }
  | { name: string; key?: string; can?: boolean; on?: boolean; mark?: 'radio' | 'check'; stay?: boolean; tip?: string; data?: Record<string, string>; run: () => void }
  | { name: string; can?: boolean; data?: Record<string, string>; sub: () => Entry[] };

/** A command by its id: its label, its first key. */
const c = (id: string, can = true, name?: string): Entry => ({ name: name ?? t(id), key: keyNames()[id], can, data: { 'data-cmd': id }, run: () => void runId(id) });
const cs = (...ids: string[]) => ids.map((i) => c(i));
const panel = (k: Kind, title = `panel.${k}`): Entry => ({ name: t(title), data: { 'data-open': k }, run: () => showPanel(k) });
const hasRange = () => !!st()?.measure?.selection;
const has = () => !!st()?.doc;

const MENUS: [string, () => Entry[]][] = [
  [
    'menu.file',
    () => [
      ...cs('app.open', 'app.open_run'),
      ...(recentFiles().length
        ? [{ name: t('ui.recent'), sub: () => recentFiles().map((f): Entry => ({ name: f.name, run: () => void openRecent(f.id) })) }]
        : []),
      { sep: true },
      { ...c('app.save', !!st()?.unsaved), data: { 'data-save': '' } } as Entry,
      // (one whose place is known can be read again)
      { ...c('file.reload', !!st()?.doc?.origin), run: () => void reloadFront() } as Entry,
      c('file.close', has() || !!st()?.run),
      ...((st()?.doc?.parts ?? []).length > 1 ? cs('file.prev_part', 'file.next_part') : []),
      { sep: true },
      {
        name: t('menu.export'),
        sub: () => cs('export.range', 'export.by_markers', 'export.csv', 'export.png', 'export.svg_light', 'export.svg_dark', 'export.svg_mono', 'list.export_csv', 'list.export_json', 'analysis.export', 'analysis.save_annotations'),
      },
    ],
  ],
  [
    'menu.edit',
    () => [
      // the last edit undone / done again, named by what it was
      { ...c('edit.undo', !!st()?.edits?.undo, st()?.edits?.undo_label ?? t('edit.undo_short')), data: { 'data-undo': '' } } as Entry,
      { ...c('edit.redo', !!st()?.edits?.redo, st()?.edits?.redo_label ?? t('edit.redo_short')), data: { 'data-redo': '' } } as Entry,
      { sep: true },
      { head: t('menu.marks') },
      c('marker.add'),
      c('marker.from_range', hasRange()),
      ...cs('marker.select', 'marker.hide_all', 'callout.add', 'cursor.a', 'cursor.b', 'cursor.clear'),
      { sep: true },
      // in the order of what is wanted (docs/design.md §6.1): look at a part, back, beside, cut
      { head: t('rb.range') },
      c('range.narrow'),
      c('range.whole', !!st()?.shown),
      c('range.open_tab'),
      { sep: true },
      { head: t('menu.cut') },
      c('range.crop', hasRange()),
      ...cs('range.crop_view', 'range.delete_before', 'range.delete_after'),
      c('range.clear', hasRange()),
    ],
  ],
  [
    'menu.view',
    () => [
      { head: t('menu.zoom') },
      ...cs('view.fit', 'view.zoom_in', 'view.zoom_out', 'view.back', 'view.time', 'view.autoset'),
      { sep: true },
      {
        name: t('menu.time_base'),
        sub: () => {
          const now = st()?.time_base;
          return (
            [
              ['time.start', now === 'Start'],
              ['time.shown', now === 'Shown'],
              ['time.trigger', now === 'Trigger'],
              ['time.marker', !!now && typeof now === 'object'],
              ['time.clock', now === 'Clock'],
              ['time.wall', now === 'Wall'],
            ] as [string, boolean][]
          ).map(([id, on]) => ({ ...c(id), mark: 'radio', on }) as Entry);
        },
      },
      {
        name: t('menu.radix'),
        sub: () =>
          ['Hex', 'Dec', 'Bin', 'Ascii'].map((r) => ({ name: t(`radix.${r.toLowerCase()}`), mark: 'radio' as const, on: st()?.layout?.radix === r, run: () => void cmd({ SetRadix: r }) })),
      },
      {
        // the tools' findings as bands on the waveform, each kind on or off
        name: t('bands.title'),
        sub: () =>
          (
            [
              ['Limits', 'limits'],
              ['Pattern', 'pattern'],
              ['Delays', 'delays'],
            ] as const
          ).map(([kind, k]) => {
            const on = !!st()?.tools?.bands?.[k];
            return { name: t(`bands.${k}`), mark: 'check' as const, on, stay: true, run: () => void cmd({ SetBands: { kind, on: !on } }) };
          }),
      },
      { sep: true },
      { head: t('menu.add') },
      ...cs('view.add', 'list.add'),
      { ...c('list.detach'), run: () => detachList() } as Entry,
      { ...c('terminal.add'), run: () => void openTerminal(null) } as Entry,
      { sep: true },
      {
        name: t('menu.arrange'),
        sub: (): Entry[] => [
          ...(
            [
              ['standard', 'layout.standard'],
              ['list', 'arrange.list'],
              ['two', 'layout.two'],
            ] as const
          ).map(([k, name]) => ({ name: t(name), data: { 'data-arrange': k }, run: () => void arrange(k) })),
          ...layoutNames().map((n) => ({ name: `★ ${n}`, data: { 'data-arrange': n }, run: () => void arrange(n) })),
          { name: t('ui.keep_layout'), data: { 'data-keep-layout': '' }, run: () => keepArrangement() },
          ...layoutNames().map((n) => ({ name: `× ${n}`, tip: t('ui.remove'), run: () => deleteSaved(n) })),
          { sep: true },
          { name: t('arrange.fixed'), tip: t('arrange.fixed_tip'), mark: 'check', on: fixed(), data: { 'data-fixed': '' }, run: () => setFixed(!fixed()) },
          { name: t('arrange.reset'), run: () => void resetScreen() },
        ],
      },
    ],
  ],
  [
    'menu.tools',
    () => [
      { head: t('menu.reading') },
      ...cs('analysis.run', 'analysis.manual'),
      c('analysis.range', hasRange()),
      panel('analysis', 'panel.analysis_settings'),
      panel('drafts'),
      c('analysis.use_for_capture'),
      { sep: true },
      { head: t('menu.measure') },
      panel('stats'),
      panel('periods'),
      panel('delays'),
      { name: t('tools.analog'), can: !!(st()?.doc?.analog ?? []).length, sub: () => [panel('spectrum'), panel('xy'), panel('persist')] },
      panel('compare'),
      { sep: true },
      { head: t('menu.find') },
      ...cs('search.focus', 'pattern.show'),
      {
        name: t('menu.goto'),
        sub: () => cs('error.next', 'error.prev', 'marker.next', 'marker.prev', 'pattern.next', 'pattern.prev', 'run.next_ng', 'run.prev_ng', 'stats.next_fail', 'stats.prev_fail', 'periods.next_outlier'),
      },
      { sep: true },
      panel('auto'),
    ],
  ],
  ['menu.help', () => [...cs('app.palette', 'app.keys', 'app.settings'), { sep: true }, ...help(), { sep: true }, { name: t('menu.about'), run: () => showSettings('about') }]],
];

/** Where Help leads (the core's `links`), each in a tab of its own. */
function help(): Entry[] {
  return ((st()?.help ?? []) as { key: string; url: string }[]).map((l) => ({ name: t(l.key), tip: `${t('help.tip')} ${l.url}`, run: () => void window.open(l.url, '_blank', 'noopener') }));
}

function Entries(p: { of: () => Entry[]; deep?: number }) {
  const [sub, setSub] = createSignal<string | null>(null);
  return (
    <For each={p.of()} keyed={false}>
      {(e0) => {
        const e = e0 as () => Record<string, never> & Entry;
        const x = () => e() as Record<string, unknown>;
        return (
          <Show when={!('sep' in e())} fallback={<hr />}>
            <Show when={!('head' in e())} fallback={<div class="mhead">{x().head as string}</div>}>
              <button
                type="button"
                role={x().mark ? `menuitem${x().mark === 'radio' ? 'radio' : 'checkbox'}` : 'menuitem'}
                aria-checked={x().mark ? (x().on ? 'true' : 'false') : undefined}
                aria-expanded={x().sub ? (sub() === x().name ? 'true' : 'false') : undefined}
                class={['mitem', { deep: !!p.deep }]}
                title={x().tip as string}
                disabled={x().can === false}
                {...((x().data as Record<string, string>) ?? {})}
                onClick={() => {
                  if (x().sub) return void setSub((s) => (s === x().name ? null : (x().name as string)));
                  if (!x().stay) closePop();
                  (x().run as () => void)();
                }}
              >
                <Show when={x().mark}>
                  <i class={['mark', x().mark as string, { on: !!x().on }]} />
                </Show>
                <span class="grow">{x().name as string}</span>
                <Show when={x().key}>
                  <span class="keys">{x().key as string}</span>
                </Show>
                <Show when={x().sub}>
                  <span class="dim">{sub() === x().name ? '▾' : '▸'}</span>
                </Show>
              </button>
              <Show when={x().sub && sub() === x().name}>
                <Entries of={x().sub as () => Entry[]} deep={(p.deep ?? 0) + 1} />
              </Show>
            </Show>
          </Show>
        );
      }}
    </For>
  );
}

/** Up and down go over the open menu's items. */
function menuKeys(e: KeyboardEvent) {
  if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
  const items = [...(e.currentTarget as HTMLElement).querySelectorAll<HTMLButtonElement>('.pop button:not(:disabled)')];
  if (!items.length) return;
  const i = items.indexOf(document.activeElement as HTMLButtonElement);
  items[(i + (e.key === 'ArrowDown' ? 1 : i < 0 ? 0 : -1) + items.length) % items.length].focus();
  e.preventDefault();
  e.stopPropagation();
}

/** The line at the top. `children`: the recordings' tabs (main.tsx). */
export function TopBar(p: { children?: unknown }) {
  const on = () => popIsOpen('menu');
  const capturing = () => !!st()?.setup?.capturing;
  const sum = () => (st()?.capture_summary ?? { parts: [], said: '' }) as { parts: string[]; said: string };
  const keys = () => (st()?.capture_keys ?? {}) as { start?: string; stop?: string };
  const all = (): Entry[] => MENUS.map(([k, of]) => ({ name: t(k), data: { 'data-menu': k }, sub: of }) as Entry);
  return (
    <header class="top">
      <div class={['has-pop', 'menus', { open: on() }]} data-pop="menu" onKeyDown={menuKeys}>
        <button type="button" class={['mbutton', { on: on() }]} data-menu="all" aria-haspopup="menu" aria-expanded={on() ? 'true' : 'false'} onClick={() => togglePop('menu')}>
          <span aria-hidden="true">☰</span> <span class="word">{t('rb.menu')}</span>
        </button>
        <Show when={on()}>
          <Pop cls="menu-pop">
            <Entries of={all} />
          </Pop>
        </Show>
      </div>
      {p.children as never}
      <div class="top-right">
        {/* what the next capture takes: the parts that fit, whole (those that do not are left out, from the last) */}
        <Show when={sum().parts.length}>
          <button
            type="button"
            class="csum"
            data-capture-summary
            title={t('rb.summary_tip')}
            aria-label={sum().said}
            onClick={() => {
              change((s) => (s.settings = null));
              void screenCmd({ Tab: 'capture' });
              void screenCmd({ Fold: false });
            }}
          >
            <span class="dim small">{t('rb.summary')}</span>
            <span class="csum-parts">
              <For each={sum().parts} keyed={false}>{(x) => <span class="csum-part">{x()}</span>}</For>
            </span>
          </button>
        </Show>
        {/* greyed until a capture can start, why under the pointer (the band and the start screen say it in words) */}
        <button type="button" class={capturing() ? 'stop' : 'go'} data-capture disabled={!capturing() && !!blocked()} data-why={capturing() ? undefined : blocked()?.text} title={capturing() ? keys().stop : (blocked()?.text ?? keys().start)} onClick={captureNow}>
          {capturing() ? `■ ${t('quick.stop')}` : `● ${t('quick.capture')}`}
        </button>
        <button
          type="button"
          class={['quiet', 'gear', { on: !!shell().settings }]}
          data-open-settings
          aria-pressed={shell().settings ? 'true' : 'false'}
          aria-label={t('side.settings')}
          title={`${t('side.settings')} ${keyNames()['app.settings'] ?? ''}`.trim()}
          onClick={() => change((x) => (x.settings = x.settings ? null : 'general'))}
        >
          <Icon of="settings" />
          <span class="word">{t('side.settings')}</span>
        </button>
      </div>
    </header>
  );
}
