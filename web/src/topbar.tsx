// The bar at the top, as the desktop app's (crates/wireskein-gui topbar.rs): the menus, and at the right the capture
// settings changed most (the core's `quick`: the device, the channels, how to capture, the trigger, each a list that
// opens) beside "Capture" (while it captures, "Stop"). A command is in one menu, under a small head of what it is for;
// the palette has them all. A menu within a menu unfolds in its place (a finger opens it as a pointer does).

import { For, Show, createEffect, createSignal, onSettled } from 'solid-js';
import { cmd, runId, st, t } from './core';
import { deleteSaved, keepArrangement, arrange, layoutNames } from './dock';
import { reloadFront } from './files';
import { Hint, Item } from './look';
import { ChannelGrid } from './start';
import { detachList, fixed, keyNames, openTerminal, phone, resetScreen, setFixed, showPanel, showSettings, type Kind } from './screen';

type Entry =
  | { sep: true }
  | { head: string }
  | { name: string; key?: string; can?: boolean; on?: boolean; mark?: 'radio' | 'check'; stay?: boolean; tip?: string; data?: Record<string, string>; run: () => void }
  | { name: string; can?: boolean; sub: () => Entry[] };

const menuOpen = createSignal<string | null>(null);
const [open, setOpen] = menuOpen;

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
      { sep: true },
      { ...c('app.save', !!st()?.unsaved), data: { 'data-save': '' } } as Entry,
      // (a recording fetched from a server can be read again; one picked or dropped cannot)
      { ...c('file.reload', !!st()?.doc?.origin), run: () => void reloadFront() } as Entry,
      c('file.close', has() || !!st()?.run),
      ...((st()?.doc?.parts ?? []).length > 1 ? cs('file.prev_part', 'file.next_part') : []),
      { sep: true },
      {
        name: t('menu.export'),
        sub: () => cs('export.range', 'export.csv', 'export.png', 'list.export_csv', 'list.export_json', 'analysis.export', 'analysis.save_annotations'),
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
      ...cs('marker.add', 'callout.add', 'cursor.a', 'cursor.b', 'cursor.clear'),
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
  ['menu.help', () => [...cs('app.palette', 'app.keys', 'app.settings'), { sep: true }, { name: t('menu.about'), run: () => showSettings('about') }]],
];

/** What opens under a button of the bar: kept inside the window, closed by a press elsewhere or Escape. */
function Pop(p: { cls: string; width?: number; children: unknown }) {
  let el!: HTMLDivElement;
  onSettled(() => {
    const at = el.parentElement!.getBoundingClientRect();
    const w = el.offsetWidth;
    el.style.left = `${Math.max(4, Math.min(at.left, window.innerWidth - w - 4))}px`;
    el.style.top = `${at.bottom + 2}px`;
    el.style.maxHeight = `${window.innerHeight - at.bottom - 10}px`;
    const away = (e: Event) => {
      if (!(e.target as HTMLElement).closest?.('.has-pop.open')) setOpen(null);
    };
    const esc = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      e.preventDefault();
      e.stopPropagation();
      const b = el.parentElement?.querySelector('button');
      setOpen(null);
      b?.focus();
    };
    window.addEventListener('pointerdown', away, true);
    window.addEventListener('keydown', esc, true);
    return () => {
      window.removeEventListener('pointerdown', away, true);
      window.removeEventListener('keydown', esc, true);
    };
  });
  return (
    <div ref={el} class={`pop ${p.cls}`} style={{ width: p.width ? `min(${p.width}px, calc(100vw - 8px))` : undefined }}>
      {p.children as never}
    </div>
  );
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
                  if (!x().stay) setOpen(null);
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

/** Up and down go over an open menu's items, left and right to the menu beside. */
function menuKeys(e: KeyboardEvent) {
  const box = (e.currentTarget as HTMLElement).closest('.menus')!;
  const items = [...box.querySelectorAll<HTMLButtonElement>('.pop button:not(:disabled)')];
  const i = items.indexOf(document.activeElement as HTMLButtonElement);
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    if (!items.length) return;
    items[(i + (e.key === 'ArrowDown' ? 1 : i < 0 ? 0 : -1) + items.length) % items.length].focus();
  } else if ((e.key === 'ArrowLeft' || e.key === 'ArrowRight') && open() && !phone()) {
    const at = MENUS.findIndex(([k]) => k === open());
    if (at < 0) return;
    const k = MENUS[(at + (e.key === 'ArrowRight' ? 1 : MENUS.length - 1)) % MENUS.length][0];
    setOpen(k);
    box.querySelector<HTMLButtonElement>(`[data-menu="${k}"]`)?.focus();
  } else return;
  e.preventDefault();
  e.stopPropagation();
}

function MenuButton(p: { id: string; name: string; of: () => Entry[] }) {
  const on = () => open() === p.id;
  return (
    <div class={['has-pop', { open: on() }]} onKeyDown={menuKeys}>
      <button
        type="button"
        class={['mbutton', { on: on() }]}
        data-menu={p.id}
        aria-haspopup="menu"
        aria-expanded={on() ? 'true' : 'false'}
        onClick={() => setOpen(on() ? null : p.id)}
        // one open: the pointer over another opens that
        onPointerEnter={(e) => e.pointerType === 'mouse' && MENUS.some(([k]) => k === open()) && setOpen(p.id)}
      >
        {p.name}
      </button>
      <Show when={on()}>
        <Pop cls="menu-pop">
          <Entries of={p.of} />
        </Pop>
      </Show>
    </div>
  );
}

export function TopBar() {
  return (
    <header class="top">
      <div class="menus">
        <Show when={!phone()} fallback={<MenuButton id="all" name="☰" of={() => MENUS.map(([k, of]) => ({ name: t(k), sub: of }))} />}>
          <For each={MENUS}>{([k, of]) => <MenuButton id={k} name={t(k)} of={of} />}</For>
        </Show>
      </div>
      <Quicks />
    </header>
  );
}

interface Quick {
  kind: 'device' | 'channels' | 'how' | 'trigger';
  name: string;
  value: string;
  enabled: boolean;
  choices: { label: string; detail: string; on: boolean; cmd: unknown }[];
  note: string | null;
}

/** The capture's settings and "Capture"; what does not fit is left to the side: first the settings' names, then the
 * settings. */
function Quicks() {
  const quick = (): Quick[] => st()?.quick ?? [];
  const capturing = () => !!st()?.setup?.capturing;
  let box!: HTMLDivElement;
  let inner!: HTMLDivElement;
  const fit = () => {
    if (!box || !inner) return;
    for (const k of ['0', '1', '2']) {
      box.dataset.fit = k;
      if (inner.offsetWidth <= box.clientWidth) return;
    }
  };
  onSettled(() => {
    const ro = new ResizeObserver(fit);
    ro.observe(box);
    return () => ro.disconnect();
  });
  createEffect(
    () => [quick().map((q) => q.name + q.value).join(), phone(), capturing(), t('quick.capture')],
    () => queueMicrotask(fit),
  );
  const start = () => {
    if (capturing()) return void runId('capture.stop');
    // with nothing to capture from yet, or something wrong: the settings
    if (!st()?.quick_ready) return void cmd({ NewCapture: { source: null, preset: null } });
    void cmd({ Capture: 'Shown' });
    void cmd({ Capture: 'Start' });
  };
  return (
    <div class="quick" ref={box}>
      <div class="quick-in" ref={inner}>
        <For each={quick()} keyed={(q) => q.kind}>
          {(q) => <Setting q={q()} busy={capturing()} />}
        </For>
        <button
          type="button"
          class={capturing() ? 'stop' : 'go'}
          data-capture
          title={keyNames()[capturing() ? 'capture.stop' : 'capture.start']}
          onClick={start}
        >
          {capturing() ? `■ ${t('quick.stop')}` : `● ${t('quick.capture')}`}
        </button>
      </div>
    </div>
  );
}

/** A setting of the bar: its value, a list under it that opens, the way to all of them at its foot. */
function Setting(p: { q: Quick; busy: boolean }) {
  const id = () => `quick.${p.q.kind}`;
  const on = () => open() === id();
  const width = () => (p.q.kind === 'channels' ? 330 : p.q.kind === 'how' ? 380 : 260);
  const press = () => {
    // (the devices are looked for as the list opens)
    if (!on() && p.q.kind === 'device') void cmd({ Capture: 'Refresh' });
    setOpen(on() ? null : id());
  };
  return (
    <div class={['has-pop', 'setting', { open: on() }]}>
      <button
        type="button"
        class="set"
        data-quick={p.q.kind}
        aria-haspopup="true"
        aria-expanded={on() ? 'true' : 'false'}
        aria-label={`${p.q.name} ${p.q.value}`}
        title={p.q.enabled ? p.q.name : `${p.q.name}: ${p.q.note ?? ''}`}
        disabled={!p.q.enabled || p.busy}
        onClick={press}
      >
        <span class="dim small qname">{p.q.name}</span>
        <span class="qvalue">{p.q.value}</span>
        <span class="dim tri">▼</span>
      </button>
      <Show when={on()}>
        <Pop cls="quick-pop" width={width()}>
          <Show when={p.q.kind !== 'channels'} fallback={<ChannelGrid />}>
            <For each={p.q.choices} keyed={false}>
              {(x) => (
                <Item
                  radio
                  on={x().on}
                  name={x().label}
                  detail={x().detail}
                  onClick={() => {
                    setOpen(null);
                    void cmd({ Capture: x().cmd } as never);
                    // its settings are on the bar now: F5 starts
                    if (p.q.kind === 'device') void cmd({ Capture: 'Shown' });
                  }}
                />
              )}
            </For>
            <Show when={p.q.note}>
              <Hint>{p.q.note}</Hint>
            </Show>
          </Show>
          <hr />
          <a href="#" data-quick-more onClick={(e) => (e.preventDefault(), setOpen(null), showPanel('capture'))}>{t('quick.more')}</a>
        </Pop>
      </Show>
    </div>
  );
}
