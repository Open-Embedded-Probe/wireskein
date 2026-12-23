// The window's structure (docs/design.md §6), as the desktop app's (crates/wireskein-gui shell.rs): the ribbon, the one
// line of results, the waveform, and the lists below it (the results' list, the channels' and the buses' tables, the
// text, the tools opened; what is chosen at their right), their height dragged, folded to their head. Nothing is at
// the waveform's sides. Which of the lists is in front and whether they are folded is the core's (`state.screen`), so
// a command brings one forward here as on the desktop. On a phone's screen the same from top to bottom, what is
// chosen one of the lists. With "Fixed arrangement" off the ribbon is over the dock (dock.tsx), and the panels are the
// dock's.

import { For, Show, createEffect, createSignal, onCleanup } from 'solid-js';
import { render } from '@solidjs/web';
import { cmd, dark, lastError, notice, onFrame, perf, requestDraw, st, t } from './core';
import { DockArea } from './dock';
import { DetailPanel } from './detail';
import { runProgress } from './files';
import { PANELS, type Single } from './kinds';
import { ListPanel } from './list';
import { JobsPanel } from './panels';
import { Settings } from './prefs';
import { ChanCard } from './chancard';
import { ResultLine } from './resultline';
import { Ribbon } from './ribbon';
import { KINDS, SIZES, TITLE, bottomOf, change, coreScreen, dev, fixed, onDetachList, phone, place, screenCmd, setSizes, shell, showPanel, sizes, type Kind } from './screen';
import { TerminalPanel } from './terminal';
import { sideScroll, watchTouch } from './touch';
import { WavePanel } from './wave';

/** The whole of a tab's screen between its bars. The settings lie over the rest (its waveforms go on). */
export function Screen() {
  const covered = () => !!shell().settings;
  return (
    <div class={['screen', { phone: phone() }]}>
      <div class="under-cover" inert={covered()}>
        <Ribbon />
        <Show when={fixed()} fallback={<DockArea />}>
          <Arranged />
        </Show>
      </div>
      <Show when={!covered()}>
        <ChanCard />
      </Show>
      <Show when={covered()}>
        <Settings />
      </Show>
      <JobsWindow />
    </div>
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

/** The fixed arrangement under the ribbon: the line of results, the waveforms, the lists below. */
function Arranged() {
  const open = () => !!st()?.doc;
  // with nothing open only the start screen
  const views = () => {
    const v = (st()?.views ?? [{ id: 1 }]) as { id: number }[];
    return open() ? v : v.slice(0, 1);
  };
  return (
    <div class="arranged">
      <ResultLine />
      <div class="mid">
        <div class="waves">
          <For each={views()} keyed={(v) => v.id}>
            {(v) => {
              const id = v().id;
              return <WavePanel view={id} onClose={() => void cmd({ CloseView: id })} />;
            }}
          </For>
        </div>
        <Under />
      </div>
    </div>
  );
}

/** The lists shown in windows of their own (not under the waveform meanwhile). */
const [away, setAway] = createSignal<number[]>([]);

/** What is chosen is shown at the lists' right: a result's row, a marker, a range or a bus by itself; the recording
 * and a channel (whose settings are the ribbon's) only when asked for (shell.rs `detail_wanted`). */
const detailWanted = () => {
  const s = shell();
  if (!st()?.doc || !s.detail_open) return false;
  const sub = st()?.detail?.subject;
  return s.detail_always || !(sub === 'Recording' || (sub && typeof sub === 'object' && 'Channel' in sub));
};

/** The lists below the waveform: their head (each list, table and tool there, its × where it can go), the one in
 * front, and what is chosen at its right. The panels behind stay as they are (their scrolling, what was typed). */
function Under() {
  const has = () => !!st()?.doc;
  const lists = () => ((st()?.lists ?? []) as { id: number }[]).filter((l) => !away().includes(l.id)).map((l) => l.id);
  // (a terminal that is a results list's text view is drawn in its list, not as a panel of its own)
  const terms = () => ((st()?.terminals ?? []) as { id: number; of_list: number | null }[]).filter((x) => x.of_list == null).map((x) => x.id);
  // what was read first (the results, the text views opened beside them), then the two tables of settings, then the
  // tools opened
  const all = () => [...lists().map((l) => `list-${l}`), ...terms().map((x) => `terminal-${x}`), 'channels', 'claims', ...shell().tools, ...(phone() && has() ? ['detail'] : [])];
  /** What the core says of a list below (`state.bottoms`): its name, what it is, whether it is a table of settings,
   * and the line it says while it has nothing to show. */
  const said = (k: string): { name: string; tip: string; settings: boolean; help: string } | undefined => {
    const kind = k.split('-')[0];
    const key = kind === 'list' ? 'results' : kind === 'claims' ? 'buses' : kind === 'terminal' ? 'text' : kind;
    return st()?.bottoms?.[key];
  };
  // the one in front: the core's (`screen.bottom`), among several lists or texts the one pressed last
  const front = () => {
    const [a, u, b] = [all(), shell().under, coreScreen().bottom];
    const of = (kind: string) => (u?.startsWith(kind) && a.includes(u) ? u : a.find((k) => k.startsWith(kind)));
    const want = typeof b === 'object' ? b.tool : b === 'results' ? of('list-') : b === 'channels' ? 'channels' : b === 'buses' ? 'claims' : of('terminal-');
    // with nothing open the channels' table (the device's lines) is what there is to see
    if (!has() && !(want && a.includes(want) && !/^(list-|claims)/.test(want))) return 'channels';
    return want && a.includes(want) ? want : a[0];
  };
  // a tool brought to the front by a command (the palette, the automation API): among those opened
  createEffect(
    () => JSON.stringify(coreScreen().bottom),
    (j) => {
      const b = JSON.parse(j);
      const k = typeof b === 'object' ? (b.tool as Kind) : null;
      if (k && KINDS.includes(k) && place(k).at === 'under' && k !== 'channels' && k !== 'claims' && !shell().tools.includes(k)) change((s) => (s.tools = [...s.tools, k]));
    },
  );
  const open = () => coreScreen().bottom_open;
  const isTool = () => !/^(list|terminal|detail|channels|claims)/.test(front() ?? '');
  const share = () => (isTool() ? sizes().tool : sizes().list);
  const nameOf = (k: string) => {
    const [kind, id] = k.split('-');
    const n = kind === 'list' ? lists() : kind === 'terminal' ? terms() : [];
    const picked = kind === 'channels' ? ((st()?.picked ?? []) as string[]).length : 0;
    return `${said(k)?.name ?? t(TITLE[kind as Kind])}${n.length > 1 ? ` ${n.indexOf(Number(id)) + 1}` : ''}${picked ? `  ${picked}` : ''}`;
  };
  const press = (k: string) => {
    change((s) => (s.under = k));
    void screenCmd({ Bottom: bottomOf(k) });
    if (!open()) void screenCmd({ BottomOpen: true });
  };
  const close = (k: string) => {
    const [kind, id] = k.split('-');
    if (kind === 'list') void cmd({ CloseList: Number(id) });
    else if (kind === 'terminal') void cmd({ CloseTerminal: Number(id) });
    else {
      change((s) => (s.tools = s.tools.filter((x) => x !== k)));
      if (front() === k) void screenCmd({ Bottom: 'results' });
    }
  };
  const goes = (k: string) => (k.startsWith('list-') ? lists().length > 1 : !['detail', 'channels', 'claims'].includes(k));
  const can = (k: string) => has() || !/^(list-|claims)/.test(k);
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
  const details = () => !phone() && open() && detailWanted();
  const toggleDetail = () => {
    const on = details();
    change((s) => (s.detail_open = s.detail_always = !on));
    if (!on && !open()) void screenCmd({ BottomOpen: true });
  };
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
      <section class={['under', { shut: !open() }]} style={{ '--h': `${share() * 100}%` }} data-under-front={front()}>
        <div class="left">
          <div class="under-head">
            <div class="under-tabs" role="tablist" ref={sideScroll}>
              <For each={all()} keyed={(k) => k}>
                {(k) => (
                  // (a table of settings: after a divider, quieter than what is looked at)
                  <span class={['utab', { on: open() && front() === k(), forsetting: !!said(k())?.settings, first: k() === 'channels' }]}>
                    <button type="button" role="tab" aria-selected={open() && front() === k() ? 'true' : 'false'} data-under={k()} title={said(k())?.tip || undefined} disabled={!can(k())} onClick={() => press(k())}>
                      {k() === 'detail' ? t('bottom.detail_of') : nameOf(k())}
                    </button>
                    <Show when={goes(k())}>
                      <button type="button" class="quiet" data-under-close={k()} title={t('settings.close')} aria-label={`${t('settings.close')} ${nameOf(k())}`} onClick={() => close(k())}>×</button>
                    </Show>
                  </span>
                )}
              </For>
            </div>
            <Show when={!phone() && has()}>
              <button type="button" class={['toggle', { on: details() }]} data-detail-toggle aria-pressed={details() ? 'true' : 'false'} title={t('bottom.detail_tip')} onClick={toggleDetail}>
                {t('bottom.detail')}
              </button>
            </Show>
            <button type="button" data-under-toggle aria-expanded={open() ? 'true' : 'false'} onClick={() => void screenCmd({ BottomOpen: !open() })}>
              {t(open() ? 'bottom.fold' : 'bottom.unfold')} {open() ? '▼' : '▲'}
            </button>
          </div>
          {/* the one in front has nothing to show: what it is for and how it gets its rows, in one quiet line */}
          <Show when={open() && said(front() ?? '')?.help}>
            <div class="under-help dim" data-under-help={front()}>
              {said(front() ?? '')!.help}
            </div>
          </Show>
          <div class="under-body">
            <For each={all()} keyed={(k) => k}>
              {(k0) => {
                const k = k0();
                const [kind, id] = k.split('-');
                return (
                  <div class={['upanel', { front: front() === k, tool: kind !== 'list' && kind !== 'terminal' }]} data-upanel={k} data-panel={kind} inert={front() !== k || !open()}>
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
          <aside class="details" style={{ '--w': `${sizes().detail}px` }} data-panel="detail">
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
