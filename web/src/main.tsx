// WireSkein's web app: a frontend of the GUI core (crates/wireskein-view, in a Web Worker through wasm-bindgen). The
// screen keeps only how it looks (the dock, the theme, the drag's inertia is the core's too): every change is a core
// command, every panel shows the core's state, every string is the core's catalogue (English and Japanese), the keys
// are the core's keymap and the palette its command list.
//
// URL parameters: file=URL (a recording to fetch), part=K, ref=URL (a second recording beside it, compared), run=DIR
// (a test run, served by `wireskein gui`), synth=1e8 (a made-up recording; lines=16), lang=ja|en,
// light=1, layout=standard|list|two|a saved name, gpu=webgl2, bench=1 (the bench on the first view), report=1,
// summaryWorkers=N (the workers that build made-up lines' summaries; 0: the core worker steps them itself).

import './style.css';
import { For, Show, createEffect, createSignal, getOwner, runWithOwner } from 'solid-js';
import { render } from '@solidjs/web';
import { activeKey, anyUnsaved, beepsPlayed, closeTab, cmd, dark, detachTab, setNotice, onFrame, keysChanged, keysList, lastError, moveTab, newTab, notice, openBytes, openSynth, perf, probeServer, ready, renameTab, renaming, requestDraw, runId, served, setDark, setOutcomeHandler, setRenaming, st, stepTab, switchTab, t, tabsShown, key as sendKey } from './core';
import { focusSpanField } from './tools';
import { PRESETS, deleteSaved, mountDock, popout, presetLayout, loadLayout, saveLayout, savedLayouts, showPanel, dockApi } from './dock';
import { Palette, setPaletteOpen } from './menu';
import { acceptDrops, autoReloadKept, diskChanged, download, exportRange, keepEtag, keepFile, keepOpen, openReferenceUrl, openRun, openUrl, originOf, pickFile, pickReference, reloadFront, runProgressLast, setAutoReload, watchServer } from './files';
import { exportPng } from './wave';
import { restoreDefinitions } from './defs';
import { restoreDrafts } from './drafts';
import { keepRules, restoreRules } from './auto';
import { installScriptApi } from './script';
import { binding, focusSearch, hooks, rememberDefaultKeys, setBinding } from './panels';
import { opening, startBench, watchOpening } from './bench';
import { gpuDevice } from './gpu';
import type { Outcome } from './protocol';
import { watchTouch } from './touch';

const params = new URLSearchParams(location.search);

// ------------------------------------------------------------------------------------------------ what comes back

function outcome(o: Outcome) {
  if (o.text) download(o.text.name, o.text.text, o.text.mime);
  // a recording given back to keep: to its file when served by `wireskein gui`, else a download
  if (o.file) keepFile(o.file);
  switch (o.ui) {
    case 'OpenPalette':
      return setPaletteOpen(true);
    case 'ShowKeys':
      return showPanel('keys');
    case 'OpenFile':
      return pickFile();
    case 'ToggleTheme':
      return setDark(!dark());
    case 'FocusSearch':
      showPanel('search');
      return setTimeout(() => focusSearch(), 50);
    case 'DetachList': {
      const p = dockApi?.panels.find((x) => x.id.startsWith('list-'));
      if (p) popout(p.id);
      return;
    }
    case 'AddAnalysis':
      return showPanel('decode');
    case 'AddTerminal':
      return hooks.openTerminal(null);
    case 'AnalysisSettings':
      return showPanel('analysis');
    case 'ExportPng': {
      const v = (st()?.views ?? []).find((x: { focus: boolean }) => x.focus)?.id ?? 1;
      return exportPng.get(v)?.();
    }
    case 'ExportRange':
      return exportRange();
    case 'OpenRun':
      return showPanel('run');
    case 'Capture':
      return showPanel('capture');
    case 'ShowSummary':
      return showPanel('summary');
    case 'SaveRecording':
      // (a capture held in memory: the desktop app's; the web's recordings come from files)
      return;
    case 'OpenReference':
      showPanel('compare');
      return pickReference();
    case 'FocusViewTime':
      return focusSpanField();
    case 'ShowStats':
      return showPanel('stats');
    case 'ShowPeriods':
      return showPanel('periods');
    case 'ShowPattern':
      return showPanel('pattern');
    case 'ShowSpectrum':
      return showPanel('spectrum');
    case 'ShowXy':
      return showPanel('xy');
    case 'ShowPersist':
      return showPanel('persist');
    case 'ShowAuto':
      return showPanel('auto');
    case 'ShowDelays':
      return showPanel('delays');
    case 'RenameTab':
      return setRenaming(activeKey());
    case 'NewTab':
      return newTab();
    case 'CloseTab':
      return closeTab(activeKey());
    case 'DetachTab':
      return openTabInWindow(activeKey());
    case 'NextTab':
      return stepTab(true);
    case 'PrevTab':
      return stepTab(false);
  }
}
setOutcomeHandler(outcome);

/** A tab opened in a new browser window (its recording's URL); said why when it cannot be, or why it stays. */
function openTabInWindow(key: number) {
  const r = detachTab(key);
  if (r === 'no-url') setNotice(t('tab.detach_no_url'));
  if (r === 'kept') setNotice(t('tab.detach_unsaved'));
}

// ------------------------------------------------------------------------------------------------ keys

/** The chords bound in the core's keymap (refreshed when it or the language changes). */
let bound = new Set<string>();
async function refreshKeys() {
  bound = new Set((await keysList()).flatMap((r) => r.keys));
}

function keyName(e: KeyboardEvent): string | null {
  if (/^Key[A-Z]$/.test(e.code)) return e.code.slice(3);
  if (/^Digit[0-9]$/.test(e.code)) return e.code.slice(5);
  if (e.key === ' ') return 'Space';
  if (['Control', 'Shift', 'Alt', 'Meta', 'Process', 'Dead', 'Unidentified'].includes(e.key)) return null;
  return e.key.length === 1 ? e.key.toUpperCase() : e.key;
}
const chordText = (c: { ctrl: boolean; alt: boolean; shift: boolean; key: string }) =>
  `${c.ctrl ? 'Ctrl+' : ''}${c.alt ? 'Alt+' : ''}${c.shift ? 'Shift+' : ''}${c.key}`;

// the panels' widgets a finger's size while the screen is used by touch
watchTouch(window);

window.addEventListener('keydown', (e) => {
  if (e.isComposing) return;
  const k = keyName(e);
  if (!k) return;
  // the question about a recording not saved holds the keys (Esc cancels it when it can be)
  const asked = st()?.confirm;
  if (asked) {
    if (k === 'Escape' && asked.cancel) {
      e.preventDefault();
      cmd({ Unsaved: 'Cancel' });
    }
    return;
  }
  const c = { ctrl: e.ctrlKey || e.metaKey, shift: e.shiftKey, alt: e.altKey, key: k };
  const b = binding();
  if (b) {
    e.preventDefault();
    setBinding(null);
    if (k !== 'Escape') cmd({ BindKey: { chord: c, id: b } }).then(refreshKeys);
    return;
  }
  const tgt = e.target as HTMLElement;
  const field = tgt.closest('input, textarea, select, [contenteditable]');
  if (field && k !== 'Escape' && !c.ctrl) return;
  // a field's own undo (Ctrl+Z / Ctrl+Y) is the field's, not the edits' (edit.undo)
  if (field && c.ctrl && !c.alt && /^[zy]$/i.test(k)) return;
  // a symbol typed with Shift ("?") is bound without it
  let use = c;
  if (!bound.has(chordText(c)) && c.shift && k.length === 1 && !/[A-Z0-9]/.test(k)) use = { ...c, shift: false };
  if (!bound.has(chordText(use))) return;
  e.preventDefault();
  sendKey(use.ctrl, use.shift, use.alt, use.key);
});

// ------------------------------------------------------------------------------------------------ not saved

// leaving the page with something kept nowhere else (markers not saved into a file): the browser asks
window.addEventListener('beforeunload', (e) => {
  if (anyUnsaved()) {
    e.preventDefault();
    e.returnValue = '';
  }
});

/** Whether a save of the recording open goes back to its file (served by `wireskein gui`, fetched from it). */
const inPlace = () => !!served()?.save && !!st()?.doc?.origin?.startsWith('/files/');

/** The core's question before a recording with something unsaved is let go (opening another, closing): save (the
 * recording with its markers as a download), discard or cancel; what waited goes on once answered. */
function UnsavedQuestion() {
  const c = () => st()?.confirm;
  const answer = (a: unknown) => cmd({ Unsaved: a });
  return (
    <Show when={c()}>
      <div class="modal-back">
        <Show when={c().reason !== 'changed'} fallback={<ChangedQuestion />}>
        <div class="modal unsaved" role="dialog" aria-modal="true">
          <h3>{t('unsaved.title')}</h3>
          <b>{c().title}</b>
          <Show when={c().capture}>
            <p class="warn">{t('unsaved.capture')}</p>
          </Show>
          <Show when={c().markers}>
            <p class="warn">{t('unsaved.markers')}</p>
          </Show>
          <Show when={c().notes}>
            <p class="warn">{t('unsaved.notes')}</p>
          </Show>
          <Show when={c().then === 'captured'}>
            <p>{t('unsaved.captured')}</p>
          </Show>
          <p>{t('unsaved.ask')}</p>
          <p class="dim small">{t(inPlace() ? 'web.save_in_place' : 'web.save_download')}</p>
          <div class="row">
            <button class="primary" data-answer="save" onClick={() => answer({ Save: { path: null } })}>{t('unsaved.save')}</button>
            <button data-answer="discard" onClick={() => answer('Discard')}>{t('unsaved.discard')}</button>
            <Show when={c().cancel}>
              <button data-answer="cancel" onClick={() => answer('Cancel')}>{t('ui.cancel')}</button>
            </Show>
          </div>
        </div>
        </Show>
      </div>
    </Show>
  );
}

/** The core's question when a save found its file changed where it is since it was fetched (`wireskein gui`
 * answered 412, nothing written): overwrite it anyway (`If-Match: *`), keep this one as a download (the file stays
 * as the other tool wrote it), or cancel (still unsaved). */
function ChangedQuestion() {
  const c = () => st()?.confirm;
  const answer = (a: unknown) => cmd({ Unsaved: a });
  return (
    <div class="modal unsaved changed" role="dialog" aria-modal="true">
      <h3>{t('unsaved.changed_title')}</h3>
      <b>{c()?.title}</b>
      <p class="warn">{t('unsaved.changed')}</p>
      <p>{t('unsaved.changed_ask')}</p>
      <div class="row">
        <button data-answer="overwrite" onClick={() => answer('Overwrite')}>{t('unsaved.overwrite')}</button>
        <button class="primary" data-answer="download" onClick={() => answer({ SaveCopy: { path: null } })}>
          {t('unsaved.save_download')}
        </button>
        <Show when={c()?.cancel}>
          <button data-answer="cancel" onClick={() => answer('Cancel')}>{t('ui.cancel')}</button>
        </Show>
      </div>
    </div>
  );
}

// ------------------------------------------------------------------------------------------------ the tabs

/** A tab for each recording open (its title, a dot while something is unsaved), × to close it (the core asks
 * about what is unsaved first), + for a new one. */
/** The type a tab dragged along the bar carries (not a file: the page's drop of files leaves it). */
const TAB_DRAG = 'application/x-wireskein-tab';

function TabBar() {
  const titleOf = (s: { doc?: { title: string }; unsaved?: unknown } | null, name?: string) =>
    name ? `${name}${s?.unsaved ? ' •' : ''}` : s?.doc ? `${s.doc.title}${s.unsaved ? ' •' : ''}` : t('tab.empty');
  const [dropAt, setDropAt] = createSignal<number | null>(null);
  return (
    <nav class="tabs" role="tablist">
      <For each={tabsShown()}>
        {(x, i) => {
          const front = () => x.key === activeKey();
          const state = () => (front() ? st() : x.state);
          // where a tab dropped here goes: before this one or after it, by the half of it the pointer is over
          const place = (e: DragEvent) => {
            const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
            return e.clientX < r.left + r.width / 2 ? i() : i() + 1;
          };
          return (
            <span
              class={['tab', { on: front(), 'drop-before': dropAt() === i(), 'drop-after': dropAt() === i() + 1 && i() === tabsShown().length - 1 }]}
              data-tab={x.key}
              role="tab"
              aria-selected={front() ? 'true' : 'false'}
              draggable={renaming() !== x.key ? 'true' : 'false'}
              title={t('tab.drag_hint')}
              onDragStart={(e) => {
                e.dataTransfer?.setData(TAB_DRAG, String(x.key));
                if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move';
              }}
              onDragOver={(e) => {
                if (!e.dataTransfer?.types.includes(TAB_DRAG)) return;
                e.preventDefault();
                e.stopPropagation();
                setDropAt(place(e));
              }}
              onDragLeave={() => setDropAt(null)}
              onDrop={(e) => {
                const k = Number(e.dataTransfer?.getData(TAB_DRAG));
                if (!k) return;
                e.preventDefault();
                e.stopPropagation();
                setDropAt(null);
                const from = tabsShown().findIndex((y) => y.key === k);
                const to = place(e);
                // its place among the others once it is taken out
                moveTab(k, to > from ? to - 1 : to);
              }}
              onDragEnd={() => setDropAt(null)}
            >
              <Show
                when={renaming() === x.key}
                fallback={
                  <a
                    href="#"
                    onClick={(e) => (e.preventDefault(), switchTab(x.key))}
                    onDblClick={(e) => (e.preventDefault(), setRenaming(x.key))}
                    onAuxClick={(e) => e.button === 1 && (e.preventDefault(), closeTab(x.key))}
                    onContextMenu={(e) => (e.preventDefault(), setRenaming(x.key))}
                  >
                    {titleOf(state(), x.name)}
                  </a>
                }
              >
                <input
                  class="tab-name"
                  data-tab-name={x.key}
                  value={x.name ?? state()?.doc?.title ?? ''}
                  placeholder={t('tab.name')}
                  ref={(el) => setTimeout(() => (el.focus(), el.select()), 0)}
                  onKeyDown={(e) => {
                    if (e.isComposing) return;
                    e.stopPropagation();
                    if (e.key === 'Enter') (renameTab(x.key, e.currentTarget.value), setRenaming(null));
                    if (e.key === 'Escape') setRenaming(null);
                  }}
                  onBlur={(e) => renaming() === x.key && (renameTab(x.key, e.currentTarget.value), setRenaming(null))}
                />
              </Show>
              <Show when={state()?.doc?.origin}>
                <button class="x" data-tab-window={x.key} title={t('tab.detach')} onClick={() => openTabInWindow(x.key)}>
                  ⧉
                </button>
              </Show>
              <button class="x" data-tab-close={x.key} title={t('tab.close')} onClick={() => closeTab(x.key)}>×</button>
            </span>
          );
        }}
      </For>
      <button class="x" data-tab-new title={t('tab.new')} onClick={() => newTab()}>+</button>
    </nav>
  );
}

// ------------------------------------------------------------------------------------------------ the app

function App() {
  let dockEl!: HTMLDivElement;
  const [over, setOver] = createSignal(false);
  const [layouts, setLayouts] = createSignal(Object.keys(savedLayouts()));
  acceptDrops(setOver);
  // the rules of automated actions kept in this browser when they change
  keepRules();
  // the keys bound, again when the language changes
  createEffect(
    () => [st()?.lang, ready(), keysChanged()] as const,
    ([, r]) => void (r && refreshKeys()),
  );
  // the dock once the core is ready: its effects owned by the app (an effect's apply owns nothing)
  const owner = getOwner();
  let mounted = false;
  createEffect(
    () => ready() && !!st(),
    (go) => {
      if (mounted || !go) return;
      mounted = true;
      runWithOwner(owner, () => mountDock(dockEl, params.get('layout') ?? 'standard'));
      start();
    },
  );
  const doc = () => st()?.doc;
  const jobs = () => (st()?.jobs ?? []).filter((j: { live: boolean }) => j.live);
  createEffect(dark, (d) => {
    document.documentElement.setAttribute('data-theme', d ? 'dark' : 'light');
    requestDraw();
  });
  createEffect(
    () => (doc() ? `${doc().title} – WireSkein` : 'WireSkein'),
    (title) => void (document.title = title),
  );
  // the summary of the results brought forward when a recording is opened or captured: not another part of it, nor
  // it read again or saved (the core's `summary::opened_key` / `opened_anew`), each tab's last one seen
  const summarySeen = new Map<number, [number, string] | null>();
  createEffect(
    () => [activeKey(), (st()?.summary?.key ?? null) as [number, string] | null, ready() && !!st()] as const,
    ([tab, now, go]) => {
      if (!go || !dockApi) return;
      const before = summarySeen.get(tab) ?? null;
      summarySeen.set(tab, now);
      // (where the layout has it: one without it is left as it is)
      const there = dockApi.panels.some((p) => p.id.startsWith('summary-'));
      if (there && now && (!before || (before[0] !== now[0] && before[1] !== now[1]))) showPanel('summary');
    },
  );
  return (
    <div class="app">
      <header class="top">
        <b class="brand">WireSkein</b>
        <button onClick={() => pickFile()} title={t('ui.open_hint')}>{t('ui.open')}</button>
        <select
          value=""
          onChange={(e) => {
            const v = e.currentTarget.value;
            e.currentTarget.value = '';
            if (v) openSynth(Number(v));
          }}
        >
          <option value="">{t('ui.synth')}…</option>
          <For each={['1e6', '1e8', '1e9']}>{(n) => <option value={n}>{n}</option>}</For>
        </select>
        <button
          data-save
          onClick={() => runId('app.save')}
          disabled={!(st()?.unsaved?.markers || st()?.unsaved?.notes)}
          title={t(inPlace() ? 'web.save_in_place' : 'web.save_download')}
        >
          {t('unsaved.save')}
        </button>
        <button onClick={() => runId('analysis.run')} disabled={!doc()}>{t('ui.analyze_again')}</button>
        <button onClick={() => runId('analysis.manual')} disabled={!doc()}>{t('panel.decode')}</button>
        <button onClick={() => runId('app.capture')}>{t('panel.capture')}</button>
        <span class="sep" />
        <select
          value=""
          title={t('ui.layouts')}
          onChange={(e) => {
            const v = e.currentTarget.value;
            e.currentTarget.value = '';
            if (v.startsWith('p:')) presetLayout(v.slice(2));
            else if (v.startsWith('s:')) loadLayout(v.slice(2));
            else if (v.startsWith('d:')) {
              deleteSaved(v.slice(2));
              setLayouts(Object.keys(savedLayouts()));
            } else if (v === 'keep') {
              const name = prompt(t('ui.keep_layout'));
              if (name) {
                saveLayout(name);
                setLayouts(Object.keys(savedLayouts()));
              }
            }
          }}
        >
          <option value="">{t('ui.layouts')}…</option>
          <For each={PRESETS}>{(p) => <option value={`p:${p}`}>{t(`layout.${p}`)}</option>}</For>
          <For each={layouts()}>{(n) => <option value={`s:${n}`}>{n}</option>}</For>
          <option value="keep">{t('ui.keep_layout')}…</option>
          <For each={layouts()}>{(n) => <option value={`d:${n}`}>× {n}</option>}</For>
        </select>
        <select onChange={(e) => showPanel(e.currentTarget.value as never)} value="">
          <option value="">{t('menu.panels')}…</option>
          <For each={['summary', 'wave', 'list', 'measure', 'stats', 'periods', 'delays', 'spectrum', 'xy', 'persist', 'pattern', 'markers', 'channels', 'claims', 'search', 'jobs', 'info', 'decode', 'keys', 'capture', 'run', 'perf']}>
            {(k) => <option value={k}>{t(`panel.${k}`)}</option>}
          </For>
        </select>
        <button onClick={() => setPaletteOpen(true)} title="Ctrl+Shift+P">{t('ui.commands')}</button>
        <span class="sep" />
        {/* the last edit undone / done again, named (undo::Edit::what) */}
        <button data-undo class="edit-step" disabled={!st()?.edits?.undo} onClick={() => runId('edit.undo')} title={`${st()?.edits?.undo_label ?? t('edit.undo_short')} (Ctrl+Z)`}>
          {st()?.edits?.undo_label ?? t('edit.undo_short')}
        </button>
        <button data-redo class="edit-step" disabled={!st()?.edits?.redo} onClick={() => runId('edit.redo')} title={`${st()?.edits?.redo_label ?? t('edit.redo_short')} (Ctrl+Shift+Z)`}>
          {st()?.edits?.redo_label ?? t('edit.redo_short')}
        </button>
        <span class="grow" />
        <button class={{ on: st()?.lang === 'En' }} onClick={() => cmd({ SetLang: 'En' })}>EN</button>
        <button class={{ on: st()?.lang === 'Ja' }} onClick={() => cmd({ SetLang: 'Ja' })}>日本語</button>
        <button onClick={() => setDark(!dark())} title={t('app.theme')}>{dark() ? '☾' : '☀'}</button>
      </header>
      <TabBar />
      {/* the file of the recording in front changed on the server's disk: read it again, or keep this one */}
      <Show when={diskChanged()}>
        <div class="disk-changed row">
          <strong>{t('disk.changed')}</strong>
          <button onClick={() => reloadFront()}>{t('disk.reload')}</button>
          <button onClick={() => keepOpen()}>{t('disk.keep')}</button>
          <label>
            <input type="checkbox" checked={!!st()?.auto_reload} onChange={(e) => setAutoReload(e.currentTarget.checked)} />
            {t('disk.auto')}
          </label>
        </div>
      </Show>
      <Show when={doc()?.failed}>
        <div class="failed">{t('doc.lost')}</div>
      </Show>
      <div class="dock" ref={dockEl} />
      <footer class="status">
        <span>{doc() ? `${doc().title} · ${doc().rate} · ${doc().length}` : t('doc.none')}</span>
        <For each={jobs()}>
          {(j: { kind: string; label: string; progress: number }) => (
            <span class="job">
              {j.kind} <progress max={1} value={j.progress} />
            </span>
          )}
        </For>
        <span class="grow" />
        <Show when={lastError()} fallback={<Show when={notice()}><span class="notice">{notice()}</span></Show>}>
          <span class="err">{lastError()}</span>
        </Show>
      </footer>
      <Palette />
      <UnsavedQuestion />
      <Show when={over()}>
        <div class="drop">{t('web.drop')}</div>
      </Show>
    </div>
  );
}

// ------------------------------------------------------------------------------------------------ what the URL asks

async function start() {
  await probeServer();
  await rememberDefaultKeys();
  const lang = params.get('lang') ?? (navigator.language.toLowerCase().startsWith('ja') ? 'ja' : 'en');
  await cmd({ SetLang: lang === 'ja' ? 'Ja' : 'En' });
  await restoreDefinitions();
  await restoreDrafts();
  await restoreRules();
  installScriptApi();
  watchOpening();
  // the recording's file on the server looked at, read again by itself when that was left on
  if (autoReloadKept()) await setAutoReload(true);
  watchServer();
  const gpu = await gpuDevice();
  const renderer = () => (params.get('gpu') === 'webgl2' || !gpu ? 'WebGL2' : 'WebGPU');
  if (params.get('bench') === '1') startBench(renderer);
  const file = params.get('file');
  const synth = params.get('synth');
  const run = params.get('run');
  if (run) {
    opening.t0 = performance.now();
    showPanel('run');
    await openRun(run);
  } else if (file) {
    opening.t0 = performance.now();
    const r = await fetch(file);
    keepEtag(file, r);
    const bytes = await r.arrayBuffer();
    opening.readMs = performance.now() - opening.t0;
    const name = decodeURIComponent(new URL(file, location.href).pathname.split('/').pop() || 'recording');
    await openBytes(name, bytes, Number(params.get('part') ?? 0), originOf(file));
    // a tab opened from another window keeps the name it had there
    const tabName = params.get('name');
    if (tabName) renameTab(activeKey(), tabName);
    const ref = params.get('ref');
    if (ref) {
      showPanel('compare');
      await openReferenceUrl(ref);
    }
  } else if (synth) {
    opening.t0 = performance.now();
    await cmd({ OpenSynth: { changes: Number(synth), lines: Number(params.get('lines') ?? 16) } });
  }
}

// for drivers (tools/smoke.mjs) and the console: the core's state as the screen has it, the last frame's areas of
// each wave view (where its strips are) and its callouts' boxes, a command sent as the screen sends it
const lastAreas = new Map<number, unknown>();
const lastCallouts = new Map<number, unknown>();
let framesSeen = 0;
onFrame((r) => {
  for (const v of r.views) {
    if (!v.frame) continue;
    const f = v.frame as { areas?: unknown; callouts?: unknown };
    lastAreas.set(v.id, f.areas);
    lastCallouts.set(v.id, f.callouts ?? []);
  }
  framesSeen++;
});
(window as unknown as { __wsk: object }).__wsk = {
  state: st,
  cmd,
  areas: (view: number) => lastAreas.get(view) ?? null,
  // the callouts' boxes as the last frame drew them on the canvas ({id, box: [x0, y0, x1, y1]}), and the frames seen
  callouts: (view: number) => lastCallouts.get(view) ?? [],
  frames: () => framesSeen,
  openUrl,
  tabs: () => tabsShown().map((x) => x.key),
  activeTab: activeKey,
  switchTab,
  closeTab,
  newTab,
  renameTab,
  moveTab,
  tabNames: () => tabsShown().map((x) => x.name ?? null),
  perf,
  served,
  notice,
  // the rules' tones played (core.ts's beep)
  beeps: beepsPlayed,
  showPanel,
  runProgressLast: () => runProgressLast,
};

render(() => <App />, document.getElementById('app')!);
