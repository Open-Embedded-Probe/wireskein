// The one line of results at the right of the ribbon's tabs (a narrow window: under them; docs/design.md §6; the core's `results::ResultLine`, `state.result_line`),
// as the desktop app draws it (crates/wireskein-gui resultline.rs): the headline, the buses found while the lists below are folded (a press
// goes to one; open, they are there), the problems only when there are any, "Add a bus" and "Analyze again", and at the right the recording in a few
// words. Quiet when all is well: only a problem has a colour that stands out. While a capture runs it says, in the
// results' place, the time run, the rate, what was taken, the backlog, and has "Stop".
//
// What the line leaves out when it has no room is the core's to say (`fitLine`: `results::fit_line`), from the widths
// measured here on a copy not seen.

import { For, Show, createEffect, createSignal, onCleanup, onSettled } from 'solid-js';
import { cmd, fitLine, runId, st, t, type LineFit } from './core';
import { levelDot, type Level } from './look';
import { listsOpen, showPanel } from './screen';

interface BusRow {
  claim: number;
  level: Level;
  name: string;
  lines: string;
  value: string;
  warn: string | null;
  tip: string;
}
interface Problem {
  level: Level;
  text: string;
  go: unknown;
}
interface Live {
  state: string;
  elapsed: string;
  rate: string;
  taken: string;
  backlog: string;
  backlog_fraction: number;
  fraction: number | null;
  losses: number;
  can_force: boolean;
  stopping: boolean;
}
/** What the line always says in words, with its button (the core's `range::LineNote`): the view narrowed and the
 * way back, the analysis of a range only, the active part offered, markers hidden. */
interface Note {
  kind: 'shown' | 'analyzed' | 'offer' | 'hidden' | 'rows' | 'rows_thin';
  text: string;
  action: string;
  command: string;
}
interface Line {
  notes: Note[];
  level: Level;
  headline: string;
  buses: BusRow[];
  problems: Problem[];
  facts: string;
  live: Live | null;
  /** the recording is being read (its analysis runs): the moving mark in the dot's place */
  working: boolean;
}

/** (The buses are the results list's chips: in the line only while the lists below are folded.) */
const line = (): Line | null => {
  const l = (st()?.result_line ?? null) as Line | null;
  return l && listsOpen() ? { ...l, buses: [] } : l;
};
const fill = (key: string, n: number | string) => t(key).replace('{n}', String(n));
/** A bus as a chip: "SPI 7.69 MHz · 8 transfers" (the core's `BusRow::chip`). */
const chip = (b: BusRow) => {
  const at = b.lines.lastIndexOf(' · ');
  return at < 0 ? `${b.name} ${b.value}` : `${b.name} ${b.lines.slice(at + 3)} · ${b.value}`;
};

export function ResultLine() {
  return (
    <div class="rline-bar" data-result-line={line()?.live ? 'live' : (line()?.level ?? '')}>
      <Show when={line()}>
        <Show when={line()!.live} fallback={<Found l={line()!} />}>
          <Capturing l={line()!.live!} />
        </Show>
      </Show>
    </div>
  );
}

/** A capture running: how it goes, and "Stop". */
function Capturing(p: { l: Live }) {
  const Fact = (q: { name: string; value: string }) => (
    <span class="fact">
      <Show when={q.name}>
        <span class="dim small">{q.name}</span>
      </Show>
      <span class="mono">{q.value}</span>
    </span>
  );
  // the time run, counted here too: a capture made in this page (the demo's) keeps the core busy to its end, and says
  // nothing on the way
  const t0 = performance.now();
  const [ran, setRan] = createSignal(0);
  const timer = setInterval(() => setRan((performance.now() - t0) / 1000), 100);
  onCleanup(() => clearInterval(timer));
  const elapsed = () => ((parseFloat(p.l.elapsed) || 0) > 0 ? p.l.elapsed : `${ran().toFixed(1)} s`);
  return (
    <>
      <i class="spin" aria-hidden="true" />
      <b class="live-state" data-live-state>{p.l.state}</b>
      <div class="live-facts">
        <Fact name={t('cap.elapsed')} value={elapsed()} />
        <Fact name="" value={p.l.rate} />
        <Fact name={t('rl.taken')} value={p.l.taken} />
        <Fact name={t('rl.backlog')} value={p.l.backlog} />
        <meter class="backlog" min={0} max={1} value={p.l.backlog_fraction} aria-label={t('rl.backlog')} />
        <Show when={p.l.fraction !== null}>
          <progress max={1} value={p.l.fraction ?? 0} />
        </Show>
        <Show when={p.l.losses > 0}>
          <b class="err" data-live-lost>{fill('rl.lost', p.l.losses)}</b>
        </Show>
        <Show when={p.l.stopping}>
          <span class="dim">{t('cap.stopping')}</span>
        </Show>
      </div>
      <span class="grow" />
      <Show when={p.l.can_force}>
        <button type="button" data-live-force onClick={() => void cmd({ Capture: 'ForceTrigger' })}>
          {t('rl.trigger_now')}
        </button>
      </Show>
      <button type="button" class="stop" data-live-stop aria-label={`${t('quick.stop')} (${p.l.state})`} onClick={() => void cmd({ Capture: 'Stop' })}>
        ■ {t('quick.stop')}
      </button>
    </>
  );
}

/** The line's notes, each with its button (`live`: the ones seen; the others are the copy measured). */
function Notes(p: { l: Line; live?: boolean }) {
  return (
    <For each={p.l.notes ?? []} keyed={false}>
      {(n) => (
        <span class="rl-note" data-line-note={p.live ? n().kind : undefined} data-kind={n().kind}>
          {/* (a second way back beside a note has no words of its own: the core's `rows_thin`) */}
          <Show when={n().text}>
            <span class="rl-note-text">{n().text}</span>
          </Show>
          <button
            type="button"
            class="small"
            data-note-action={p.live ? n().kind : undefined}
            aria-label={n().text ? `${n().action} (${n().text})` : n().action}
            onClick={() => void runId(n().command)}
          >
            {n().action}
          </button>
        </span>
      )}
    </For>
  );
}

/** What was found, in a line. */
function Found(p: { l: Line }) {
  const has = () => !!st()?.doc;
  const [fit, setFit] = createSignal<LineFit | null>(null);
  let bar!: HTMLDivElement;
  let meas!: HTMLDivElement;
  let last = '';
  const refit = () => {
    if (!bar?.isConnected || !meas) return;
    const w = (sel: string) => [...meas.querySelectorAll<HTMLElement>(sel)].map((e) => e.offsetWidth + 6);
    const one = (sel: string) => w(sel).reduce((a, b) => a + b, 0);
    const asked = {
      total: bar.clientWidth,
      head: one('.rl-head'),
      // (the notes are never left out for room: counted with what is always there)
      fixed: has() ? one('.rl-fixed') : 0,
      facts: p.l.facts ? one('.rl-facts') : 0,
      problems: w('.rl-problem'),
      buses: w('.rl-bus'),
    };
    const key = JSON.stringify(asked);
    if (key === last) return;
    last = key;
    void fitLine(asked).then((f) => key === last && setFit(f));
  };
  onSettled(() => {
    const ro = new ResizeObserver(refit);
    ro.observe(bar);
    ro.observe(meas);
    return () => ro.disconnect();
  });
  createEffect(
    () => JSON.stringify(p.l),
    () => queueMicrotask(refit),
  );
  const goBus = async (b: BusRow) => {
    const o = await cmd({ ShowSummaryTarget: { Bus: { claim: b.claim } } });
    if (o.ok) showPanel('list');
  };
  // (a bus, or what was found on it: its list shown beside the waveform)
  const goProblem = async (go: unknown) => {
    const o = await cmd({ ShowSummaryTarget: go } as never);
    if (o.ok && go && typeof go === 'object' && ('Bus' in go || 'Findings' in go)) showPanel('list');
  };
  const quiet = () => ['ok', 'dim', 'note'].includes(p.l.level);
  const Head = () => (
    <span class={['rl-head', { loud: !quiet() }]} data-level={p.l.level}>
      <i class={`dot ${levelDot(p.l.level)}`} />
      <b class="rl-headline" title={p.l.headline}>{p.l.headline}</b>
    </span>
  );
  const shownBuses = () => (fit()?.buses ?? []).map((i) => p.l.buses[i]).filter(Boolean);
  const shownProblems = () => (fit()?.problems ?? []).map((i) => p.l.problems[i]).filter(Boolean);
  return (
    <>
      <div class="rl-found" ref={bar} style={{ '--head': fit()?.head_cut != null ? `${fit()!.head_cut}px` : undefined }}>
        <span class={['rl-head', { loud: !quiet(), cut: fit()?.head_cut != null }]} data-headline={p.l.level} data-working={p.l.working ? '' : undefined}>
          <Show when={p.l.working} fallback={<i class={`dot ${levelDot(p.l.level)}`} />}>
            <i class="spin" aria-hidden="true" />
          </Show>
          <b class="rl-headline" title={p.l.headline}>{p.l.headline}</b>
        </span>
        <Show when={has()}>
          <Notes l={p.l} live />
          <For each={shownBuses()} keyed={false}>
            {(b) => (
              <button type="button" class="chip rl-bus" data-line-bus={b().claim} title={b().tip} onClick={() => void goBus(b())}>
                {chip(b())}
              </button>
            )}
          </For>
          <For each={shownProblems()} keyed={false}>
            {(x) => (
              <button type="button" class="chip rl-problem" data-line-problem data-level={x().level} onClick={() => x().go && void goProblem(x().go)}>
                {x().level === 'note' ? '' : '⚠ '}{x().text}
              </button>
            )}
          </For>
          <Show when={(fit()?.hidden ?? 0) > 0}>
            <button type="button" class="small" data-line-more onClick={() => showPanel('summary')}>
              {fill('rl.more_problems', fit()!.hidden)}
            </button>
          </Show>
          <button type="button" data-line-add onClick={(e) => showPanel('decode', e.currentTarget.getBoundingClientRect().left)}>
            ＋ {t('rl.add_bus')}
          </button>
          <button type="button" data-line-again onClick={() => void runId('analysis.run')}>
            {t('analysis.run')}
          </button>
        </Show>
        <span class="grow" />
        <Show when={fit()?.facts && p.l.facts}>
          <span class="mono dim rl-facts" data-line-facts>{p.l.facts}</span>
        </Show>
      </div>
      {/* every part as it would be drawn: not seen, only measured */}
      <div class="rl-measure" ref={meas} inert aria-hidden="true">
        <Head />
        <span class="rl-fixed">
          <Notes l={p.l} />
          <button type="button" class="small">{fill('rl.more_problems', 99)}</button>
          <button type="button">＋ {t('rl.add_bus')}</button>
          <button type="button">{t('analysis.run')}</button>
        </span>
        <span class="mono rl-facts">{p.l.facts}</span>
        <For each={p.l.buses} keyed={false}>{(b) => <button type="button" class="chip rl-bus">{chip(b())}</button>}</For>
        <For each={p.l.problems} keyed={false}>{(x) => <button type="button" class="chip rl-problem">⚠ {x().text}</button>}</For>
      </div>
    </>
  );
}
