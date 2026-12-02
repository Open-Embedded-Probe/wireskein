// The waveform tools' panels (the measurements table, every period with its histogram, the pattern search) and the
// field of the time span a view shows. Each shows the core's view of them (crates/wireskein-view-wasm tools.rs:
// texts already made under the time base) and sends commands; the core works them out (as jobs when long).

import { For, Show, createEffect, createSignal, onCleanup } from 'solid-js';
import { cmd, periodRows, st, t } from './core';

const SCOPES = ['View', 'Selection', 'Whole'] as const;
const scopeKey = (s: string) => ({ View: 'stats.scope_view', Selection: 'stats.scope_selection', Whole: 'stats.scope_whole' })[s] ?? s;
const Dim = (p: { children: unknown }) => <p class="dim small">{p.children as string}</p>;
const None = () => <p class="dim">{t('doc.none')}</p>;

function ScopeSelect(p: { now: string; on: (s: string) => void; name: string }) {
  return (
    <label>
      {t('stats.scope')}{' '}
      <select data-scope={p.name} value={p.now} onChange={(e) => p.on(e.currentTarget.value)}>
        <For each={SCOPES}>{(s) => <option value={s}>{t(scopeKey(s))}</option>}</For>
      </select>
    </label>
  );
}

/** A view's time span as text in its bar: typed, Enter shows it (`ViewTimeText` on that view). */
let focusSpan: (() => void) | null = null;
export const focusSpanField = () => focusSpan?.();

export function SpanField(p: { view: number }) {
  let input!: HTMLInputElement;
  const [typing, setTyping] = createSignal(false);
  const shown = () => (st()?.tools?.spans ?? []).find((x: { view: number }) => x.view === p.view)?.text ?? '';
  createEffect(() => {
    const s = shown();
    if (!typing() && input) input.value = s;
  });
  const focused = () => (st()?.views ?? []).find((v: { id: number; focus: boolean }) => v.id === p.view)?.focus;
  createEffect(() => {
    if (focused()) focusSpan = () => (input.focus(), input.select());
  });
  const go = async () => {
    // (the text taken first: once not typing, the field shows the view again)
    const text = input.value;
    if (!focused()) await cmd({ FocusView: p.view });
    await cmd({ ViewTimeText: text });
    setTyping(false);
    input.blur();
  };
  return (
    <Show when={st()?.doc}>
      <input
        ref={input}
        class="span"
        data-span={p.view}
        placeholder={t('time.span_hint')}
        title={`${t('time.span')} · ${t('time.span_hint')}`}
        // the whole text chosen, so a span typed takes its place
        onFocus={() => (setTyping(true), input.select())}
        onBlur={() => setTyping(false)}
        // the text goes when it is committed (Enter), not half-typed or while a word is being converted (IME)
        onKeyDown={(e) => {
          if (e.key === 'Enter' && !e.isComposing) go();
          if (e.key === 'Escape') input.blur();
        }}
      />
    </Show>
  );
}

/** The measurements table: worked out while this panel is shown (it follows every move of the view). */
export function StatsPanel() {
  // on while shown, in whichever tab is in front (each tab's session has its own)
  createEffect(() => {
    const m = st()?.tools?.measures;
    if (m && !m.on) cmd({ Measure: { On: true } });
  });
  onCleanup(() => void cmd({ Measure: { On: false } }));
  const m = () => st()?.tools?.measures;
  const v = () => m()?.view;
  const names = () => [...(st()?.doc?.lines ?? []).map((n: string) => [n, false]), ...(st()?.doc?.analog ?? []).map((n: string) => [n, true])] as [string, boolean][];
  const chosen = (n: string) => !m()?.lines || m().lines.includes(n);
  const [lo, setLo] = createSignal('');
  const [hi, setHi] = createSignal('');
  const levels = () => m()?.levels ?? { lo: 0.1, hi: 0.9, absolute: false };
  const shownLevel = (x: number) => (levels().absolute ? String(x) : String(Math.round(x * 1000) / 10));
  const setLevels = (absolute: boolean) => {
    const a = Number(lo() || shownLevel(levels().lo));
    const b = Number(hi() || shownLevel(levels().hi));
    if (!Number.isFinite(a) || !Number.isFinite(b)) return;
    const same = absolute === levels().absolute;
    cmd({ Measure: { Levels: same ? { lo: absolute ? a : a / 100, hi: absolute ? b : b / 100, absolute } : { ...(absolute ? { lo: levels().lo, hi: levels().hi } : { lo: 0.1, hi: 0.9 }), absolute } } });
    setLo('');
    setHi('');
  };
  return (
    <Show when={st()?.doc} fallback={<None />}>
      <div class="row wrap">
        <ScopeSelect name="stats" now={m()?.scope ?? 'View'} on={(s) => cmd({ Measure: { Scope: s } })} />
        <details class="lines">
          <summary>{t('stats.lines')}</summary>
          <div class="row">
            <button onClick={() => cmd({ Measure: { Lines: null } })}>{t('stats.all')}</button>
            <button onClick={() => cmd({ Measure: { Lines: [] } })}>{t('stats.none')}</button>
          </div>
          <For each={names()}>
            {([n, analog]) => (
              <label class="block">
                <input type="checkbox" checked={chosen(n)} onChange={(e) => cmd({ Measure: { Line: { name: n, on: e.currentTarget.checked } } })} />
                {analog ? `${n} ~` : n}
              </label>
            )}
          </For>
        </details>
      </div>
      <Show when={(st()?.doc?.analog ?? []).length}>
        <div class="row wrap">
          {t('stats.levels')}{' '}
          <input class="num" data-level="lo" value={lo() || shownLevel(levels().lo)} onInput={(e) => setLo(e.currentTarget.value)} onKeyDown={(e) => e.key === 'Enter' && setLevels(levels().absolute)} />
          –
          <input class="num" data-level="hi" value={hi() || shownLevel(levels().hi)} onInput={(e) => setHi(e.currentTarget.value)} onKeyDown={(e) => e.key === 'Enter' && setLevels(levels().absolute)} />
          <button classList={{ on: !levels().absolute }} onClick={() => setLevels(false)}>{t('stats.levels_share')}</button>
          <button classList={{ on: levels().absolute }} onClick={() => setLevels(true)}>{t('stats.levels_abs')}</button>
          <button onClick={() => setLevels(levels().absolute)}>{t('stats.set')}</button>
        </div>
      </Show>
      <Show when={v()?.range} fallback={<Dim>{t('stats.no_range')}</Dim>}>
        <Dim>{`${v().range[0]} – ${v().range[1]} (${v().range[2]})`}</Dim>
      </Show>
      <Show when={v()?.busy}>
        <Dim>{t('stats.busy')}</Dim>
      </Show>
      <Show when={v()?.range && !(v()?.lines ?? []).length}>
        <Dim>{t('stats.empty')}</Dim>
      </Show>
      <For each={v()?.lines ?? []}>
        {(l: { name: string; analog: boolean; values: [string, string][]; stats: Record<string, string>[] }) => (
          <div class="stat-line" data-stat-line={l.name}>
            <h4>{l.analog ? `${l.name} ~` : l.name}</h4>
            <table class="kv">
              <tbody>
                <For each={l.values}>{([k, x]) => <tr><td>{k}</td><td>{x}</td></tr>}</For>
              </tbody>
            </table>
            <Show when={l.stats.length}>
              <table class="grid">
                <thead>
                  <tr><th /><For each={['stats.min', 'stats.mean', 'stats.max', 'stats.sd', 'stats.n']}>{(k) => <th>{t(k)}</th>}</For></tr>
                </thead>
                <tbody>
                  <For each={l.stats}>
                    {(r) => (
                      <tr><td>{r.what}</td><td>{r.min}</td><td>{r.mean}</td><td>{r.max}</td><td>{r.sd}</td><td>{r.n}</td></tr>
                    )}
                  </For>
                </tbody>
              </table>
            </Show>
          </div>
        )}
      </For>
      <Show when={(v()?.lines ?? []).some((l: { analog: boolean }) => l.analog)}>
        <Dim>{t('stats.analog_hint')}</Dim>
      </Show>
    </Show>
  );
}

const ROW_H = 20;

/** Every period of a line: its line and scope, the statistics with the jitter, the histogram, the rows. */
export function PeriodsPanel() {
  const p = () => st()?.tools?.periods;
  const v = () => p()?.view;
  return (
    <Show when={st()?.doc} fallback={<None />}>
      <div class="row wrap">
        <label>
          {t('periods.line')}{' '}
          <select data-periods-line value={p()?.line ?? ''} onChange={(e) => cmd({ Periods: { Line: e.currentTarget.value || null } })}>
            <option value="">–</option>
            <For each={st()?.doc?.lines ?? []}>{(n: string) => <option value={n}>{n}</option>}</For>
          </select>
        </label>
        <ScopeSelect name="periods" now={p()?.scope ?? 'Whole'} on={(s) => cmd({ Periods: { Scope: s } })} />
        <label>
          {t('periods.bins')}{' '}
          <input class="num" type="number" min="4" max="1024" value={p()?.bins ?? 64} onChange={(e) => cmd({ Periods: { Bins: Number(e.currentTarget.value) } })} />
        </label>
      </div>
      <Show when={!p()?.line}>
        <Dim>{t('periods.choose')}</Dim>
      </Show>
      <Show when={p()?.busy}>
        <Dim>{t('stats.busy')}</Dim>
      </Show>
      <Show when={v()}>
        <div class="row wrap">
          <span data-periods-rows={v().rows}>{t('periods.rows')}: {v().rows}</span>
          <span>{t('periods.freq')}: {v().frequency}</span>
          <span classList={{ warn: v().outliers > 0, dim: !v().outliers }}>{t('periods.outliers')}: {v().outliers}</span>
          <button title={t('periods.prev_outlier')} onClick={() => cmd({ Periods: 'PrevOutlier' })}>◀</button>
          <button title={t('periods.next_outlier')} onClick={() => cmd({ Periods: 'NextOutlier' })}>▶</button>
        </div>
        <Show when={v().truncated}>
          <p class="warn small">{t('periods.truncated')}</p>
        </Show>
        <table class="grid">
          <thead>
            <tr><th /><For each={['stats.min', 'stats.mean', 'stats.max', 'periods.jitter', 'periods.pp', 'stats.n']}>{(k) => <th>{t(k)}</th>}</For></tr>
          </thead>
          <tbody>
            <For each={v().stats}>
              {(r: Record<string, string>) => (
                <tr classList={{ sel: r.width === v().width }}>
                  <td><a href="#" onClick={(e) => (e.preventDefault(), cmd({ Periods: { Width: r.width } }))}>{r.what}</a></td>
                  <td>{r.min}</td><td>{r.mean}</td><td>{r.max}</td><td>{r.sd}</td><td>{r.pp}</td><td>{r.n}</td>
                </tr>
              )}
            </For>
          </tbody>
        </table>
        <div class="row">
          <b>{t('periods.hist')}</b>
          <For each={['Period', 'High', 'Low']}>
            {(w) => (
              <button classList={{ on: v().width === w }} onClick={() => cmd({ Periods: { Width: w } })}>
                {t(`stats.${w.toLowerCase()}`)}
              </button>
            )}
          </For>
        </div>
        <Histogram v={v()} />
        <Dim>{t('periods.hint')}</Dim>
        <Rows n={v().rows} shown={p()?.shown ?? null} />
      </Show>
    </Show>
  );
}

/** The histogram's bars (outliers in the error colour), with what lies past its range at either end. */
function Histogram(p: { v: { bars: { count: number; outlier: boolean; from: string; to: string }[]; below: number; above: number; peak: number; lo: string; hi: string } }) {
  const bars = () => {
    const v = p.v;
    const out: { count: number; outlier: boolean; tip: string }[] = [];
    if (v.below) out.push({ count: v.below, outlier: true, tip: `< ${v.lo}: ${v.below}` });
    for (const b of v.bars) out.push({ count: b.count, outlier: b.outlier, tip: `${b.from} – ${b.to}: ${b.count}` });
    if (v.above) out.push({ count: v.above, outlier: true, tip: `> ${v.hi}: ${v.above}` });
    return out;
  };
  return (
    <div class="hist" data-hist={bars().length}>
      <div class="bars">
        <For each={bars()}>
          {(b) => (
            <div
              class="bar"
              classList={{ outlier: b.outlier }}
              title={b.tip}
              style={{ height: b.count ? `${Math.max(2, (b.count / Math.max(1, p.v.peak)) * 100)}%` : '0' }}
            />
          )}
        </For>
      </div>
      <div class="row ends">
        <span class="dim small">{p.v.lo}</span>
        <span class="grow" />
        <span class="dim small">{p.v.hi}</span>
      </div>
    </div>
  );
}

/** Every cycle as a row, only those in view asked for; a click shows it on the waveform. */
function Rows(p: { n: number; shown: number | null }) {
  let box!: HTMLDivElement;
  const [first, setFirst] = createSignal(0);
  const [rows, setRows] = createSignal<Record<string, unknown>[]>([]);
  const count = 40;
  createEffect(() => {
    // asked again when the table, the scroll or the state changes
    void st()?.tools?.periods?.view;
    void p.shown;
    periodRows(first(), count).then(setRows);
  });
  createEffect(() => {
    const s = p.shown;
    if (s !== null && box && (s < first() || s >= first() + count - 4)) box.scrollTop = Math.max(0, s - 5) * ROW_H;
  });
  const heads = ['col.index', 'periods.start', 'stats.period', 'stats.high', 'stats.low', 'periods.freq', 'stats.duty'];
  return (
    <div class="prows" ref={box} onScroll={() => setFirst(Math.floor(box.scrollTop / ROW_H))}>
      <div style={{ height: `${(p.n + 1) * ROW_H}px`, position: 'relative' }}>
        <table class="grid" style={{ position: 'absolute', top: `${first() * ROW_H}px` }}>
          <thead>
            <tr><For each={heads}>{(k) => <th>{t(k)}</th>}</For></tr>
          </thead>
          <tbody>
            <For each={rows()}>
              {(r) => {
                const o = r.outlier as boolean[];
                return (
                  <tr class="prow" classList={{ sel: !!r.shown }} data-prow={r.row as number} onClick={() => cmd({ Periods: { Show: r.row } })}>
                    <td classList={{ err: o.some((x) => x) }}>{r.row as number}</td>
                    <td>{r.start as string}</td>
                    <td classList={{ err: o[0] }}>{r.period as string}</td>
                    <td classList={{ err: o[1] }}>{r.high as string}</td>
                    <td classList={{ err: o[2] }}>{r.low as string}</td>
                    <td>{r.freq as string}</td>
                    <td>{r.duty as string}</td>
                  </tr>
                );
              }}
            </For>
          </tbody>
        </table>
      </div>
    </div>
  );
}

/** Seconds as `parse_secs` reads them back. */
function secsText(x: number) {
  const a = Math.abs(x);
  if (a === 0) return '0s';
  if (a >= 1) return `${x}s`;
  if (a >= 1e-3) return `${+(x * 1e3).toPrecision(6)}ms`;
  if (a >= 1e-6) return `${+(x * 1e6).toPrecision(6)}us`;
  return `${+(x * 1e9).toPrecision(6)}ns`;
}
/** A time typed ("1.5ms", "250 ns", a number of seconds) in seconds, or null. */
function parseSecs(s: string): number | null {
  const m = /^\s*([-+]?\d*\.?\d+(?:e[-+]?\d+)?)\s*(s|ms|us|µs|ns|ps)?\s*$/i.exec(s);
  if (!m) return null;
  const div = { s: 1, ms: 1e3, us: 1e6, µs: 1e6, ns: 1e9, ps: 1e12 }[(m[2] ?? 's').toLowerCase() as 's'] ?? 1;
  return Number(m[1]) / div;
}

/** The pattern search: per line a level and an edge, a width condition, the scope; searching, the hits. */
export function PatternPanel() {
  const ps = () => st()?.tools?.pattern;
  const term = (n: string) => (ps()?.pattern?.terms ?? []).find((x: { line: string }) => x.line === n) ?? { level: 'X', edge: 'None' };
  const setTerm = (line: string, level: string, edge: string) => cmd({ Pattern: { Term: { line, level, edge } } });
  const width = () => ps()?.pattern?.width ?? null;
  const ofValue = () => {
    const w = width();
    if (!w) return '';
    return w.of === 'Gap' ? 'gap' : `pulse:${w.of.Pulse}`;
  };
  const setWidth = (w: unknown) => cmd({ Pattern: { Width: w } });
  const base = () => width() ?? { of: 'Gap', cmp: 'Gt', a: 1e-6, b: 0 };
  const [a, setA] = createSignal<string | null>(null);
  const [b, setB] = createSignal<string | null>(null);
  const commitAB = () => {
    const w = width();
    if (!w) return;
    const x = parseSecs(a() ?? secsText(w.a));
    const y = parseSecs(b() ?? secsText(w.b));
    if (x === null || y === null) return;
    setA(null);
    setB(null);
    setWidth({ ...w, a: x, b: y });
  };
  return (
    <Show when={st()?.doc} fallback={<None />}>
      <Dim>{t('pattern.hint')}</Dim>
      <div class="row">
        <ScopeSelect name="pattern" now={ps()?.scope ?? 'View'} on={(s) => cmd({ Pattern: { Scope: s } })} />
      </div>
      <table class="grid pattern">
        <thead>
          <tr><th>{t('periods.line')}</th><th>{t('pattern.level')}</th><th>{t('pattern.edge')}</th></tr>
        </thead>
        <tbody>
          <For each={st()?.doc?.lines ?? []}>
            {(n: string) => (
              <tr data-pattern-line={n}>
                <td>{n}</td>
                <td>
                  <For each={[['X', 'X'], ['Low', '0'], ['High', '1']]}>
                    {([l, s]) => (
                      <button classList={{ on: term(n).level === l }} data-level={l} onClick={() => setTerm(n, l, term(n).edge)}>{s}</button>
                    )}
                  </For>
                </td>
                <td>
                  <For each={[['None', '–', ''], ['Rising', '↑', 'pattern.rising'], ['Falling', '↓', 'pattern.falling'], ['Any', '↕', 'pattern.either']]}>
                    {([e, s, k]) => (
                      <button classList={{ on: term(n).edge === e }} data-edge={e} title={k ? t(k) : ''} onClick={() => setTerm(n, term(n).level, e)}>{s}</button>
                    )}
                  </For>
                </td>
              </tr>
            )}
          </For>
        </tbody>
      </table>
      <div class="row wrap">
        {t('pattern.width')}{' '}
        <select
          data-width-of
          value={ofValue()}
          onChange={(e) => {
            const v = e.currentTarget.value;
            if (!v) return setWidth(null);
            setWidth({ ...base(), of: v === 'gap' ? 'Gap' : { Pulse: v.slice(6) } });
          }}
        >
          <option value="">{t('pattern.width_none')}</option>
          <For each={st()?.doc?.lines ?? []}>{(n: string) => <option value={`pulse:${n}`}>{`${t('pattern.pulse_of')} ${n}`}</option>}</For>
          <option value="gap">{t('pattern.gap')}</option>
        </select>
        <Show when={width()}>
          <For each={[['Gt', 'pattern.gt'], ['Lt', 'pattern.lt'], ['Between', 'pattern.between']]}>
            {([c, k]) => (
              <button classList={{ on: width().cmp === c }} data-cmp={c} onClick={() => setWidth({ ...width(), cmp: c })}>{t(k)}</button>
            )}
          </For>
          <input class="num" data-width-a value={a() ?? secsText(width().a)} onInput={(e) => setA(e.currentTarget.value)} onChange={commitAB} onKeyDown={(e) => e.key === 'Enter' && commitAB()} />
          <Show when={width().cmp === 'Between'}>
            –
            <input class="num" data-width-b value={b() ?? secsText(width().b)} onInput={(e) => setB(e.currentTarget.value)} onChange={commitAB} onKeyDown={(e) => e.key === 'Enter' && commitAB()} />
          </Show>
        </Show>
      </div>
      <div class="row">
        <button class="primary" data-pattern-run onClick={() => cmd({ Pattern: 'Run' })}>{t('pattern.search')}</button>
        <button onClick={() => cmd({ Pattern: 'Clear' })}>{t('pattern.clear')}</button>
      </div>
      <div class="row" data-pattern-hits={ps()?.count ?? ''}>
        <Show
          when={!ps()?.busy}
          fallback={<span class="dim">{t('pattern.searching')}</span>}
        >
          <Show when={ps()?.searched} fallback={<span class="dim">{t('pattern.not_searched')}</span>}>
            <Show when={ps()?.count} fallback={<span>{t('pattern.no_hits')}</span>}>
              <b>{ps()?.cur !== null && ps()?.cur !== undefined ? `${ps().cur + 1} / ` : ''}{ps()?.count} {t('pattern.hits')}</b>
              <button title={t('ui.prev')} onClick={() => cmd({ Pattern: 'Prev' })}>◀</button>
              <button title={t('ui.next')} data-pattern-next onClick={() => cmd({ Pattern: 'Next' })}>▶</button>
            </Show>
          </Show>
        </Show>
      </div>
    </Show>
  );
}
