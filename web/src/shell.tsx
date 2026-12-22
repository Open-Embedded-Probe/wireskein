// The window's structure, as the desktop app's (crates/wireskein-gui shell.rs): the bar on the left (Capture, Results,
// Channels, Find, Measure; Settings at its foot), one side beside it, the waveform in the middle, the results list,
// the text and the tools opened under it, and the details of what is chosen (a column at the right of a wide window,
// else at the right of what is under the waveform). On a phone's screen the bar is at the bottom, a side a sheet over
// the lower part, and the details one of what is under the waveform. With "Fixed arrangement" off the same panels are
// the dock's (dock.tsx); the bar on the left then brings them forward.

import { For, Show, createEffect, createSignal, onCleanup } from 'solid-js';
import { render } from '@solidjs/web';
import { cmd, dark, lastError, notice, onFrame, perf, requestDraw, st, t } from './core';
import { DockArea } from './dock';
import { DetailPanel } from './detail';
import { runProgress } from './files';
import { PANELS, type Single } from './kinds';
import { ListPanel } from './list';
import { Icon, Title } from './look';
import { JobsPanel } from './panels';
import { Settings } from './prefs';
import { SIDES, SIDE_KIND, SIZES, TITLE, change, dev, dockFront, fixed, onDetachList, openTerminal, phone, setSizes, shell, showPanel, sizes, wide, type Kind, type Side } from './screen';
import { TerminalPanel } from './terminal';
import { watchTouch } from './touch';
import { WavePanel } from './wave';

/** The whole of a tab's screen between its bars. The settings lie over the rest (its waveforms go on). */
export function Screen() {
  const covered = () => !!shell().settings;
  return (
    <div class={['screen', { phone: phone() }]}>
      <Rail />
      <div class="room">
        <Show when={fixed()} fallback={<div class="under-cover" inert={covered()}><DockArea /></div>}>
          <div class="under-cover" inert={covered()}>
            <Arranged />
          </div>
        </Show>
        <Show when={covered()}>
          <Settings />
        </Show>
      </div>
      <JobsWindow />
    </div>
  );
}

/** The bar on the left. In the fixed arrangement the item shown pressed again folds its side away. */
function Rail() {
  const on = (s: Side) => {
    const x = shell();
    if (x.settings) return false;
    return fixed() ? x.side_open && x.side === s : dockFront().includes(SIDE_KIND[s]);
  };
  const press = (s: Side) => {
    if (on(s) && fixed() && !shell().page) change((x) => (x.side_open = false));
    else showPanel(SIDE_KIND[s]);
  };
  return (
    <nav class="rail">
      <For each={SIDES}>
        {(s) => (
          <button type="button" class={{ on: on(s) }} data-side={s} aria-pressed={on(s) ? 'true' : 'false'} onClick={() => press(s)}>
            <Icon of={s} />
            <span>{t(`side.${s}`)}</span>
          </button>
        )}
      </For>
      <span class="grow" />
      <button
        type="button"
        class={{ on: !!shell().settings }}
        data-side="settings"
        aria-pressed={shell().settings ? 'true' : 'false'}
        title="Ctrl+,"
        onClick={() => change((x) => (x.settings = x.settings ? null : 'general'))}
      >
        <Icon of="settings" />
        <span>{t('side.settings')}</span>
      </button>
    </nav>
  );
}

/** The edge between two parts, dragged to size them (a double click: as at first). `to` is given the pointer's move
 * from where the drag began. */
function Edge(p: { upright: boolean; name: string; begin: () => number; to: (from: number, d: number) => void; reset: () => void }) {
  const down = (e: PointerEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    const at = p.upright ? e.clientX : e.clientY;
    const from = p.begin();
    const move = (ev: PointerEvent) => p.to(from, (p.upright ? ev.clientX : ev.clientY) - at);
    const up = () => {
      el.removeEventListener('pointermove', move);
      el.removeEventListener('pointerup', up);
      el.removeEventListener('pointercancel', up);
    };
    el.addEventListener('pointermove', move);
    el.addEventListener('pointerup', up);
    el.addEventListener('pointercancel', up);
  };
  return <div class={['edge', { upright: p.upright }]} data-edge={p.name} role="separator" onPointerDown={down} onDblClick={() => p.reset()} />;
}

const widthOf = (sel: string) => document.querySelector<HTMLElement>(sel)?.offsetWidth ?? 0;

/** The fixed arrangement: the side, the waveforms, what is under them, the details. */
function Arranged() {
  const open = () => !!st()?.doc;
  // with nothing open only the start screen (and the side, once asked for)
  const views = () => {
    const v = (st()?.views ?? [{ id: 1 }]) as { id: number }[];
    return open() ? v : v.slice(0, 1);
  };
  const column = () => wide() && open() && shell().detail_open;
  return (
    <div class="arranged">
      <Show when={shell().side_open}>
        <aside class="side" style={{ '--w': `${sizes().side}px` }}>
          <SideContent />
        </aside>
        <Edge upright name="side" begin={() => widthOf('.arranged > .side')} to={(w, d) => setSizes({ side: w + d })} reset={() => setSizes({ side: SIZES.side })} />
      </Show>
      <div class="mid">
        <div class="waves">
          <For each={views()} keyed={(v) => v.id}>
            {(v) => {
              const id = v().id;
              return <WavePanel view={id} onClose={() => void cmd({ CloseView: id })} />;
            }}
          </For>
        </div>
        {/* (with nothing open, a tool asked for all the same: a definition written before there is a recording) */}
        <Show when={open() || shell().tools.length > 0}>
          <Under />
        </Show>
      </div>
      <Show when={column()}>
        <Edge upright name="detail" begin={() => widthOf('.arranged > .details')} to={(w, d) => setSizes({ detail: w - d })} reset={() => setSizes({ detail: SIZES.detail })} />
        <aside class="details" style={{ '--w': `${sizes().detail}px` }}>
          <DetailPanel />
        </aside>
      </Show>
    </div>
  );
}

/** The side's content: the way back from a page and its title, and the panel. */
function SideContent() {
  const kind = () => (shell().page ?? SIDE_KIND[shell().side]) as Single;
  return (
    <div class="pad" data-panel={kind()}>
      <Show when={phone()}>
        <button class="quiet side-close" title={t('settings.close')} onClick={() => change((s) => (s.side_open = false))}>×</button>
      </Show>
      <Show when={shell().page}>
        <a href="#" class="back" title={t('side.back')} onClick={(e) => (e.preventDefault(), change((s) => (s.page = null)))}>
          ‹ {t(`side.${shell().side}`)}
        </a>
        <Title>{t(TITLE[kind()])}</Title>
      </Show>
      <Show when={kind()} keyed>
        {(k: Single) => {
          const C = PANELS[k];
          return <C />;
        }}
      </Show>
    </div>
  );
}

/** The lists shown in windows of their own (not under the waveform meanwhile). */
const [away, setAway] = createSignal<number[]>([]);

/** What is under the waveform: its head (each panel there, its × where it can go), the panel in front, and in a
 * narrower window the details at its right. The panels behind stay as they are (their scrolling, what was typed). */
function Under() {
  const lists = () => ((st()?.lists ?? []) as { id: number }[]).filter((l) => !away().includes(l.id)).map((l) => l.id);
  const terms = () => ((st()?.terminals ?? []) as { id: number }[]).map((x) => x.id);
  const all = () => [...lists().map((l) => `list-${l}`), ...terms().map((x) => `terminal-${x}`), ...shell().tools, ...(phone() ? ['detail'] : [])];
  const front = () => (all().includes(shell().under ?? '') ? shell().under! : all()[0]);
  const open = () => shell().under_open;
  const isTool = () => !/^(list|terminal|detail)/.test(front() ?? '');
  const share = () => (isTool() ? sizes().tool : sizes().list);
  const nameOf = (k: string) => {
    const [kind, id] = k.split('-');
    const n = kind === 'list' ? lists() : kind === 'terminal' ? terms() : [];
    return `${t(TITLE[kind as Kind])}${n.length > 1 ? ` ${n.indexOf(Number(id)) + 1}` : ''}`;
  };
  const close = (k: string) => {
    const [kind, id] = k.split('-');
    if (kind === 'list') void cmd({ CloseList: Number(id) });
    else if (kind === 'terminal') void cmd({ CloseTerminal: Number(id) });
    else change((s) => (s.tools = s.tools.filter((x) => x !== k)));
  };
  const goes = (k: string) => (k.startsWith('list-') ? lists().length > 1 : k !== 'detail');
  const popOut = (id: number) => {
    const w = window.open('./popout.html', '', `popup,width=640,height=760,left=${window.screenX + window.outerWidth - 40},top=${window.screenY + 40}`);
    if (!w) return;
    setAway((a) => [...a, id]);
    const start = () => {
      const d = w.document;
      d.documentElement.dataset.theme = dark() ? 'dark' : 'light';
      for (const s of document.querySelectorAll('style, link[rel=stylesheet]')) d.head.appendChild(s.cloneNode(true));
      d.title = nameOf(`list-${id}`);
      watchTouch(w);
      const el = d.createElement('div');
      el.className = 'panel';
      d.body.appendChild(el);
      const dispose = render(() => <ListPanel list={id} />, el);
      let gone = false;
      const back = () => {
        if (gone) return;
        gone = true;
        windows.delete(w);
        dispose();
        setAway((a) => a.filter((x) => x !== id));
      };
      windows.set(w, back);
      w.addEventListener('pagehide', back);
    };
    if (w.document.readyState === 'complete' && w.location.href !== 'about:blank') start();
    else w.addEventListener('load', start);
  };
  const windows = new Map<Window, () => void>();
  const shut = () => {
    for (const [w, back] of [...windows]) {
      back();
      w.close();
    }
  };
  window.addEventListener('pagehide', shut);
  onDetachList(() => lists().length && popOut(lists()[0]));
  onCleanup(() => {
    window.removeEventListener('pagehide', shut);
    onDetachList(null);
    shut();
  });
  createEffect(dark, (d) => {
    for (const w of windows.keys()) w.document.documentElement.dataset.theme = d ? 'dark' : 'light';
  });
  // a panel brought to the front draws what came meanwhile
  createEffect(
    () => [front(), open()],
    () => requestDraw(),
  );
  const details = () => !wide() && !phone() && shell().detail_open && open() && !!st()?.doc;
  return (
    <>
      <Show when={open()} fallback={<div class="edge still" />}>
        <Edge
          upright={false}
          name="under"
          begin={() => document.querySelector<HTMLElement>('.under')?.offsetHeight ?? 0}
          to={(h, d) => {
            const mid = document.querySelector<HTMLElement>('.mid')?.offsetHeight ?? 1;
            setSizes({ [isTool() ? 'tool' : 'list']: (h - d) / mid });
          }}
          reset={() => setSizes(isTool() ? { tool: SIZES.tool } : { list: SIZES.list })}
        />
      </Show>
      <section class={['under', { shut: !open() }]} style={{ '--h': `${share() * 100}%` }}>
        <div class="left">
          <div class="under-head">
            <div class="under-tabs">
              <For each={all()} keyed={(k) => k}>
                {(k) => (
                  <span class={['utab', { on: open() && front() === k() }]}>
                    <button type="button" data-under={k()} onClick={() => change((s) => ([s.under, s.under_open] = [k(), true]))}>{nameOf(k())}</button>
                    <Show when={goes(k())}>
                      <button type="button" class="quiet" data-under-close={k()} title={t('settings.close')} onClick={() => close(k())}>×</button>
                    </Show>
                  </span>
                )}
              </For>
              {/* the text on a bus: a terminal made at the first click */}
              <Show when={!terms().length}>
                <span class="utab">
                  <button type="button" data-under="terminal" onClick={() => void openTerminal(null)}>{t('bottom.text')}</button>
                </span>
              </Show>
            </div>
            <Show when={!phone()}>
              <button
                type="button"
                class={['toggle', { on: shell().detail_open }]}
                data-detail-toggle
                title={t(shell().detail_open ? 'detail.close' : 'detail.open')}
                onClick={() =>
                  change((s) => {
                    s.detail_open = !s.detail_open;
                    if (s.detail_open) s.under_open = true;
                  })
                }
              >
                {t('panel.detail')}
              </button>
            </Show>
            <button type="button" class="quiet" data-under-toggle title={t(open() ? 'bottom.hide' : 'bottom.show')} onClick={() => change((s) => (s.under_open = !s.under_open))}>
              {open() ? '▼' : '▲'}
            </button>
          </div>
          <div class="under-body">
            <For each={all()} keyed={(k) => k}>
              {(k0) => {
                const k = k0();
                const [kind, id] = k.split('-');
                return (
                  <div class={['upanel', { front: front() === k, tool: kind !== 'list' && kind !== 'terminal' }]} data-upanel={k} inert={front() !== k || !open()}>
                    {kind === 'list' ? <ListPanel list={Number(id)} onDetach={() => popOut(Number(id))} /> : kind === 'terminal' ? <TerminalPanel term={Number(id)} /> : (() => {
                      const C = PANELS[k as Single];
                      return <C />;
                    })()}
                  </div>
                );
              }}
            </For>
          </div>
        </div>
        <Show when={details()}>
          <Edge upright name="detail" begin={() => widthOf('.under > .details')} to={(w, d) => setSizes({ detail: w - d })} reset={() => setSizes({ detail: SIZES.detail })} />
          <aside class="details" style={{ '--w': `${sizes().detail}px` }}>
            <DetailPanel />
          </aside>
        </Show>
      </section>
    </>
  );
}

/** The background work, in a window over the rest (the status line opens it). */
function JobsWindow() {
  return (
    <Show when={shell().jobs && fixed()}>
      <div class="jobs-window" role="dialog" aria-label={t('panel.jobs')}>
        <div class="row">
          <b class="grow">{t('panel.jobs')}</b>
          <button class="quiet" title={t('settings.close')} onClick={() => change((s) => (s.jobs = false))}>×</button>
        </div>
        <JobsPanel />
      </div>
    </Show>
  );
}

const fmtBytes = (n: number) => (n >= 1e9 ? `${(n / 1e9).toFixed(2)} GB` : n >= 1e6 ? `${(n / 1e6).toFixed(1)} MB` : n >= 1e3 ? `${(n / 1e3).toFixed(1)} kB` : `${n} B`);

/** The line at the foot: the device, the background work, a capture going, what was lost, the run; at the right where
 * the pointer is, what was said last. */
export function StatusBar() {
  const live = () => ((st()?.jobs ?? []) as { live: boolean; progress: number }[]).filter((j) => j.live);
  const work = () => {
    const l = live();
    if (l.length) return `${t('panel.jobs')} ${l.length} (${Math.round((l.reduce((a, j) => a + j.progress, 0) / l.length) * 100)} %)`;
    const c = st()?.claims;
    return c ? t(c.error ? 'results.analysis_failed' : 'status.analysed') : null;
  };
  const device = () => (st()?.setup?.device ? (st()?.quick?.[0]?.value ?? '') : null);
  const run = () => st()?.run;
  const judging = () => (run() && !run().verified && !run().error ? runProgress() : null);
  const [frames, setFrames] = createSignal('');
  let seen = 0;
  let from = performance.now();
  const off = onFrame(() => {
    seen++;
    const now = performance.now();
    if (!dev() || now - from < 500) return;
    setFrames(`${Math.round((seen * 1000) / (now - from))} fps · ${perf.last.roundTrip.toFixed(1)} ms · ${perf.last.draw.toFixed(2)} ms · ${(perf.mem.wasm / 1e6).toFixed(0)} MB`);
    seen = 0;
    from = now;
  });
  onCleanup(() => (off as unknown as (() => void) | undefined)?.());
  return (
    <footer class="status">
      <span class="device">
        <i class={`dot ${device() ? 'v-pass' : 'v-dim'}`} /> {device() ? t('status.connected').replace('{device}', device()!) : t('status.no_device')}
      </span>
      <Show when={work()}>
        <button class="quiet" data-jobs title={t('status.jobs_tip')} onClick={() => (fixed() ? change((s) => (s.jobs = !s.jobs)) : showPanel('jobs'))}>{work()}</button>
      </Show>
      <Show when={live().length}>
        <button class="quiet" title={t('ui.cancel')} onClick={() => cmd('CancelAllJobs')}>×</button>
      </Show>
      <Show when={st()?.setup?.capturing && st()?.setup?.progress}>
        {(p) => <span>{t('cap.state_running')}{p().fraction != null ? ` (${Math.round(p().fraction * 100)} %)` : ''} · {fmtBytes(p().bytes)}</span>}
      </Show>
      <Show when={st()?.doc?.failed}>
        <span class="err" data-lost>{t('doc.lost')}</span>
      </Show>
      <Show when={run()}>
        <Show when={!judging()} fallback={<span>{t('job.verify')} {Math.round((judging()?.progress ?? 0) * 100)} %</span>}>
          <span class={{ err: !!run().error || !!run().ng }}>{run().error ? t('ui.run_failed') : run().summary}</span>
        </Show>
      </Show>
      <span class="grow message">
        <Show when={lastError()} fallback={<Show when={notice()}><span class="notice" title={notice()!}>{notice()}</span></Show>}>
          <span class="err" title={lastError()!}>{lastError()}</span>
        </Show>
      </span>
      <Show when={dev()}><span class="mono">{frames()}</span></Show>
      <Show when={st()?.at}><span class="mono at">{st().at}</span></Show>
    </footer>
  );
}
