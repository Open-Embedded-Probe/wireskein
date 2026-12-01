// WireSkein's web app: a frontend of the GUI core (crates/wireskein-view, in a Web Worker through wasm-bindgen). The
// screen keeps only how it looks (the dock, the theme, the drag's inertia is the core's too): every change is a core
// command, every panel shows the core's state, every string is the core's catalogue (English and Japanese), the keys
// are the core's keymap and the palette its command list.
//
// URL parameters: file=URL (a recording to fetch), part=K, synth=1e8 (a made-up recording; lines=16), lang=ja|en,
// light=1, layout=standard|list|two|a saved name, gpu=webgl2, bench=1 (the bench on the first view), report=1.

import './style.css';
import { For, Show, createEffect, createRoot, createSignal, on } from 'solid-js';
import { render } from 'solid-js/web';
import { cmd, dark, keysList, lastError, openBytes, ready, requestDraw, runId, setDark, setOutcomeHandler, st, t, key as sendKey } from './core';
import { PRESETS, deleteSaved, mountDock, popout, presetLayout, loadLayout, saveLayout, savedLayouts, showPanel, dockApi } from './dock';
import { Palette, setPaletteOpen } from './menu';
import { acceptDrops, download, exportRange, pickFile } from './files';
import { exportPng } from './wave';
import { binding, focusSearch, rememberDefaultKeys, setBinding } from './panels';
import { opening, startBench, watchOpening } from './bench';
import { gpuDevice } from './gpu';
import type { Outcome } from './protocol';

const params = new URLSearchParams(location.search);

// ------------------------------------------------------------------------------------------------ what comes back

function outcome(o: Outcome) {
  if (o.text) download(o.text.name, o.text.text, o.text.mime);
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
  }
}
setOutcomeHandler(outcome);

// ------------------------------------------------------------------------------------------------ keys

/** The chords bound in the core's keymap (refreshed when it or the language changes). */
let bound = new Set<string>();
async function refreshKeys() {
  bound = new Set((await keysList()).flatMap((r) => r.keys));
}
createEffect(on(() => [st()?.lang, ready()], () => ready() && refreshKeys()));

function keyName(e: KeyboardEvent): string | null {
  if (/^Key[A-Z]$/.test(e.code)) return e.code.slice(3);
  if (/^Digit[0-9]$/.test(e.code)) return e.code.slice(5);
  if (e.key === ' ') return 'Space';
  if (['Control', 'Shift', 'Alt', 'Meta', 'Process', 'Dead', 'Unidentified'].includes(e.key)) return null;
  return e.key.length === 1 ? e.key.toUpperCase() : e.key;
}
const chordText = (c: { ctrl: boolean; alt: boolean; shift: boolean; key: string }) =>
  `${c.ctrl ? 'Ctrl+' : ''}${c.alt ? 'Alt+' : ''}${c.shift ? 'Shift+' : ''}${c.key}`;

window.addEventListener('keydown', (e) => {
  if (e.isComposing) return;
  const k = keyName(e);
  if (!k) return;
  const c = { ctrl: e.ctrlKey || e.metaKey, shift: e.shiftKey, alt: e.altKey, key: k };
  const b = binding();
  if (b) {
    e.preventDefault();
    setBinding(null);
    if (k !== 'Escape') cmd({ BindKey: { chord: c, id: b } }).then(refreshKeys);
    return;
  }
  const tgt = e.target as HTMLElement;
  if (tgt.closest('input, textarea, select, [contenteditable]') && k !== 'Escape' && !c.ctrl) return;
  // a symbol typed with Shift ("?") is bound without it
  let use = c;
  if (!bound.has(chordText(c)) && c.shift && k.length === 1 && !/[A-Z0-9]/.test(k)) use = { ...c, shift: false };
  if (!bound.has(chordText(use))) return;
  e.preventDefault();
  sendKey(use.ctrl, use.shift, use.alt, use.key);
});

// ------------------------------------------------------------------------------------------------ the app

function App() {
  let dockEl!: HTMLDivElement;
  const [over, setOver] = createSignal(false);
  const [layouts, setLayouts] = createSignal(Object.keys(savedLayouts()));
  acceptDrops(setOver);
  let mounted = false;
  createEffect(() => {
    if (mounted || !ready() || !st()) return;
    mounted = true;
    // a root of its own: the dock's effects outlive this one's next run
    createRoot(() => mountDock(dockEl, params.get('layout') ?? 'standard'));
    start();
  });
  const doc = () => st()?.doc;
  const jobs = () => (st()?.jobs ?? []).filter((j: { live: boolean }) => j.live);
  createEffect(() => {
    document.documentElement.setAttribute('data-theme', dark() ? 'dark' : 'light');
    requestDraw();
  });
  createEffect(() => (document.title = doc() ? `${doc().title} – WireSkein` : 'WireSkein'));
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
            if (v) cmd({ OpenSynth: { changes: Number(v), lines: 16 } });
          }}
        >
          <option value="">{t('ui.synth')}…</option>
          <For each={['1e6', '1e8', '1e9']}>{(n) => <option value={n}>{n}</option>}</For>
        </select>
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
          <For each={['wave', 'list', 'measure', 'markers', 'channels', 'claims', 'search', 'jobs', 'info', 'decode', 'keys', 'capture', 'run', 'perf']}>
            {(k) => <option value={k}>{t(`panel.${k}`)}</option>}
          </For>
        </select>
        <button onClick={() => setPaletteOpen(true)} title="Ctrl+Shift+P">{t('ui.commands')}</button>
        <span class="grow" />
        <button classList={{ on: st()?.lang === 'En' }} onClick={() => cmd({ SetLang: 'En' })}>EN</button>
        <button classList={{ on: st()?.lang === 'Ja' }} onClick={() => cmd({ SetLang: 'Ja' })}>日本語</button>
        <button onClick={() => setDark(!dark())} title={t('app.theme')}>{dark() ? '☾' : '☀'}</button>
      </header>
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
        <Show when={lastError()}>
          <span class="err">{lastError()}</span>
        </Show>
      </footer>
      <Palette />
      <Show when={over()}>
        <div class="drop">{t('web.drop')}</div>
      </Show>
    </div>
  );
}

// ------------------------------------------------------------------------------------------------ what the URL asks

async function start() {
  await rememberDefaultKeys();
  const lang = params.get('lang') ?? (navigator.language.toLowerCase().startsWith('ja') ? 'ja' : 'en');
  await cmd({ SetLang: lang === 'ja' ? 'Ja' : 'En' });
  watchOpening();
  const gpu = await gpuDevice();
  const renderer = () => (params.get('gpu') === 'webgl2' || !gpu ? 'WebGL2' : 'WebGPU');
  if (params.get('bench') === '1') startBench(renderer);
  const file = params.get('file');
  const synth = params.get('synth');
  if (file) {
    opening.t0 = performance.now();
    const r = await fetch(file);
    const bytes = await r.arrayBuffer();
    opening.readMs = performance.now() - opening.t0;
    await openBytes(decodeURIComponent(file.split('/').pop() ?? 'recording'), bytes, Number(params.get('part') ?? 0));
  } else if (synth) {
    opening.t0 = performance.now();
    await cmd({ OpenSynth: { changes: Number(synth), lines: Number(params.get('lines') ?? 16) } });
  }
}

// for drivers (tools/smoke.mjs) and the console: the core's state as the screen has it
(window as unknown as { __wsk: object }).__wsk = { state: st };

render(() => <App />, document.getElementById('app')!);
