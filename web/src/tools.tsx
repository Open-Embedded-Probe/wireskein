// The waveform tools' panels (the measurements table, every period with its histogram, the pattern search) and the
// field of the time span a view shows. Each shows the core's view of them (crates/wireskein-view-wasm tools.rs:
// texts already made under the time base) and sends commands; the core works them out (as jobs when long).

import { For, Show, createEffect, createSignal, onCleanup } from 'solid-js';
import { cmd, delayRows, periodRows, st, t } from './core';
import { holds } from './look';

/** The panels of each tool shown now (a picture's for the automation API too, `panelshot.tsx`). */
const showing: Record<string, number> = {};
/** A tool worked out while a panel of it is shown, in whichever tab is in front (each tab's session has its own):
 *  turned on when its state says it is off, and off when the last of its panels goes (a panel drawn for a picture
 *  leaves the one on the screen working). */
function keepOn(tool: 'Measure' | 'Spectrum' | 'Xy' | 'Persist', state: () => { on?: boolean } | undefined) {
  showing[tool] = (showing[tool] ?? 0) + 1;
  createEffect(state, (p) => {
    if (p && !p.on) cmd({ [tool]: { On: true } } as never);
  });
  onCleanup(() => {
    showing[tool]--;
    if (!showing[tool]) void cmd({ [tool]: { On: false } } as never);
  });
}

const SCOPES = ['View', 'Selection', 'Whole'] as const;
const scopeKey = (s: string) => ({ View: 'stats.scope_view', Selection: 'stats.scope_selection', Whole: 'stats.scope_whole' })[s] ?? s;
const Dim = (p: { children: unknown }) => <p class="dim small">{p.children as string}</p>;
const None = () => <p class="dim">{t('doc.none')}</p>;

/** A tool's table written out (CSV or JSON: a download, as the core's `ExportTool` gives it back). */
export function ExportButtons(p: { table: unknown; name: string }) {
  return (
    <span class="row" data-export={p.name}>
      <button data-export-csv onClick={() => cmd({ ExportTool: { table: p.table, format: 'Csv' } })}>{t('export.csv')}</button>
      <button data-export-json onClick={() => cmd({ ExportTool: { table: p.table, format: 'Json' } })}>{t('export.json')}</button>
    </span>
  );
}

interface BusSource {
  source: unknown;
  label: string;
}
const busKey = (b: unknown) => JSON.stringify(b ?? null);

/** A stage's bus value condition: the bus (a parallel bus, a layer's values) and the value typed ("0x50", "!=5",
 * "0x10..0x1f", "!16..31"; empty: none), sent on Enter or when the field is left (`PatternCmd::BusText`). */
function BusRow(p: { stage: number | null; now: { source: unknown; cmp: Record<string, unknown> } | null }) {
  const buses = () => (st()?.tools?.buses ?? []) as BusSource[];
  let sel!: HTMLSelectElement;
  let text!: HTMLInputElement;
  const cmpText = (c: Record<string, unknown> | undefined) => {
    if (!c) return '';
    const hex = (x: unknown) => `0x${Number(x).toString(16)}`;
    const [k, v] = Object.entries(c)[0] ?? [];
    if (k === 'Eq') return hex(v);
    if (k === 'Ne') return `!=${hex(v)}`;
    const [a, b] = (v as number[]) ?? [0, 0];
    return `${k === 'Out' ? '!' : ''}${hex(a)}..${hex(b)}`;
  };
  const send = () => {
    const src = buses().find((b) => busKey(b.source) === sel.value)?.source ?? null;
    cmd({ Pattern: { BusText: { stage: p.stage, source: src, text: text.value } } });
  };
  return (
    <Show when={buses().length || p.now}>
      <div class="row wrap" data-pattern-bus={p.stage ?? 1}>
        <span title={t('busval.sources_hint')}>{t('busval.bus')}</span>
        <select ref={sel} value={busKey(p.now?.source)} onChange={() => (text.value.trim() || sel.value === 'null') && send()}>
          <option value="null">{t('busval.none')}</option>
          <For each={buses()}>{(b) => <option value={busKey(b.source)} selected={busKey(b.source) === busKey(p.now?.source)}>{b.label}</option>}</For>
        </select>
        <input
          ref={text}
          class="num"
          data-bus-value
          placeholder="0x50, 0x10..0x1f"
          title={t('busval.hint')}
          value={cmpText(p.now?.cmp)}
          onChange={send}
          onKeyDown={(e) => e.key === 'Enter' && !e.isComposing && send()}
        />
      </div>
    </Show>
  );
}

interface AnalogCond {
  line: string;
  edge: string;
}

/** A stage's analog crossing (an analog trigger searched in the recording): the line (none: none), the edge, the
 * level, the hysteresis and the holdoff as typed; all of it sent as text when any changes (`PatternCmd::AnalogText`). */
function AnalogRow(p: { stage: number | null; now: AnalogCond | null }) {
  const lines = () => (st()?.doc?.analog ?? []) as string[];
  const texts = () => ((st()?.tools?.pattern?.analog_texts ?? [])[p.stage === null ? 0 : p.stage + 1] ?? ['', '', '']) as string[];
  let sel!: HTMLSelectElement;
  const fields: HTMLInputElement[] = [];
  const send = (edge?: string) =>
    cmd({
      Pattern: {
        AnalogText: {
          stage: p.stage,
          line: sel.value || null,
          edge: edge ?? p.now?.edge ?? 'Rising',
          level: fields[0]?.value ?? '',
          hysteresis: fields[1]?.value ?? '',
          holdoff: fields[2]?.value ?? '',
        },
      },
    });
  return (
    <Show when={lines().length || p.now}>
      <div class="row wrap" data-pattern-analog={p.stage === null ? 1 : p.stage + 2}>
        <span title={t('pattern.analog_hint')}>{t('pattern.analog')}</span>
        <select ref={sel} data-analog-line aria-label={t('pattern.analog')} value={p.now?.line ?? ''} onChange={() => send()}>
          <option value="">{t('pattern.analog_none')}</option>
          <For each={lines()}>{(n) => <option value={n}>{n}</option>}</For>
        </select>
        <Show when={p.now}>
          <For each={[['Rising', '↑', 'pattern.rising'], ['Falling', '↓', 'pattern.falling'], ['Any', '↕', 'pattern.either']]}>
            {([e, s, k]) => (
              <button class={{ on: (p.now?.edge === 'None' ? 'Rising' : p.now?.edge) === e }} data-analog-edge={e} title={t(k)} onClick={() => send(e)}>{s}</button>
            )}
          </For>
          <For each={[['pattern.analog_level', 'pattern.analog_auto'], ['pattern.analog_hysteresis', 'pattern.analog_auto'], ['persist.holdoff', '']]}>
            {([k, hint], i) => (
              <label>
                {t(k)}{' '}
                <input
                  ref={(el) => (fields[i()] = el)}
                  class="num"
                  data-analog-field={i()}
                  placeholder={hint ? t(hint) : '0'}
                  value={texts()[i()] ?? ''}
                  onChange={() => send()}
                  onKeyDown={(e) => e.key === 'Enter' && !e.isComposing && send()}
                />
              </label>
            )}
          </For>
        </Show>
      </div>
    </Show>
  );
}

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
  createEffect(
    () => [shown(), typing()] as const,
    ([s, ty]) => {
      if (!ty && input) input.value = s;
    },
  );
  const focused = () => (st()?.views ?? []).find((v: { id: number; focus: boolean }) => v.id === p.view)?.focus;
  createEffect(focused, (f) => {
    if (f) focusSpan = () => (input.focus(), input.select());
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
  keepOn('Measure', () => st()?.tools?.measures);
  const m = () => st()?.tools?.measures;
  const v = () => m()?.view;
  const names = () => [...(st()?.doc?.lines ?? []).map((n: string) => [n, false]), ...(st()?.doc?.analog ?? []).map((n: string) => [n, true])] as [string, boolean][];
  const chosen = (n: string) => !m()?.lines || m().lines.includes(n);
  const [lo, setLo] = createSignal('');
  const [hi, setHi] = createSignal('');
  // the line whose own levels are set ('': every line without its own)
  const [levelsOf, setLevelsOf] = createSignal('');
  const of = () => ((st()?.doc?.analog ?? []).includes(levelsOf()) ? levelsOf() : '');
  const own = () => (of() ? m()?.setup?.lines?.[of()]?.levels : undefined);
  const levels = () => own() ?? m()?.levels ?? { lo: 0.1, hi: 0.9, absolute: false, of_view: false };
  const shownLevel = (x: number) => (levels().absolute ? String(x) : String(Math.round(x * 1000) / 10));
  // shares of the range measured, shares of the scale shown (of_view), or values
  const setLevels = (absolute: boolean, of_view = !absolute && !!levels().of_view) => {
    const a = Number(lo() || shownLevel(levels().lo));
    const b = Number(hi() || shownLevel(levels().hi));
    if (!Number.isFinite(a) || !Number.isFinite(b)) return;
    const same = absolute === levels().absolute;
    const l = same ? { lo: absolute ? a : a / 100, hi: absolute ? b : b / 100, absolute, of_view } : { ...(absolute ? { lo: levels().lo, hi: levels().hi } : { lo: 0.1, hi: 0.9 }), absolute, of_view };
    cmd({ Measure: of() ? { LineLevels: { line: of(), levels: l } } : { Levels: l } });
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
        <Show when={(st()?.tools?.buses ?? []).length}>
          <details class="lines" data-measure-buses>
            <summary>{t('busval.add')}</summary>
            <Dim>{t('busval.sources_hint')}</Dim>
            <For each={(st()?.tools?.buses ?? []) as BusSource[]}>
              {(b) => (
                <label class="block">
                  <input
                    type="checkbox"
                    data-measure-bus={b.label}
                    checked={(m()?.setup?.buses ?? []).some((x: unknown) => busKey(x) === busKey(b.source))}
                    onChange={(e) => cmd({ Measure: { Bus: { source: b.source, on: e.currentTarget.checked } } })}
                  />
                  {b.label}
                </label>
              )}
            </For>
          </details>
        </Show>
        <ExportButtons table="Measures" name="measures" />
        <Show when={v()?.range}>
          <span class="dim small">{`${v().range[0]} – ${v().range[1]} (${v().range[2]})`}</span>
        </Show>
      </div>
      <Show when={(st()?.doc?.analog ?? []).length}>
        <div class="row wrap">
          {t('stats.levels_of')}{' '}
          <select ref={holds(() => of())}
            data-levels-of
            value={of()}
            onChange={(e) => {
              setLevelsOf(e.currentTarget.value);
              setLo('');
              setHi('');
            }}
          >
            <option value="">{t('stats.levels_every')}</option>
            <For each={(st()?.doc?.analog ?? []) as string[]}>{(n) => <option value={n}>{n}</option>}</For>
          </select>{' '}
          {t('stats.levels')}{' '}
          <input class="num" data-level="lo" value={lo() || shownLevel(levels().lo)} onInput={(e) => setLo(e.currentTarget.value)} onKeyDown={(e) => e.key === 'Enter' && setLevels(levels().absolute)} />
          –
          <input class="num" data-level="hi" value={hi() || shownLevel(levels().hi)} onInput={(e) => setHi(e.currentTarget.value)} onKeyDown={(e) => e.key === 'Enter' && setLevels(levels().absolute)} />
          <button class={{ on: !levels().absolute && !levels().of_view }} onClick={() => setLevels(false, false)}>{t('stats.levels_share')}</button>
          <button class={{ on: !levels().absolute && !!levels().of_view }} data-levels-view title={t('stats.levels_view_hint')} onClick={() => setLevels(false, true)}>{t('stats.levels_view')}</button>
          <button class={{ on: levels().absolute }} onClick={() => setLevels(true)}>{t('stats.levels_abs')}</button>
          <button onClick={() => setLevels(levels().absolute)}>{t('stats.set')}</button>
          <Show when={own()}>
            <button data-levels-drop onClick={() => cmd({ Measure: { LineLevels: { line: of(), levels: null } } })}>{t('stats.levels_drop')}</button>
          </Show>
        </div>
      </Show>
      <Show when={!v()?.range}>
        <Dim>{t('stats.no_range')}</Dim>
      </Show>
      <Show when={v()?.busy}>
        <Dim>{t('stats.busy')}</Dim>
      </Show>
      <Show when={v()?.range && !(v()?.lines ?? []).length}>
        <Dim>{t('stats.empty')}</Dim>
      </Show>
      <Show when={v()?.limits}>
        <div class="row wrap" data-limit-fails={v().fails_total}>
          <b class={{ err: v().fails_total > 0, pass: !v().fails_total }}>
            {t('limits.fails')}: {v().cur_fail !== null && v().cur_fail !== undefined ? `${v().cur_fail + 1} / ` : ''}{v().fails_total}
          </b>
          <button title={t('limits.prev')} onClick={() => cmd({ Measure: 'PrevFail' })}>◀</button>
          <button title={t('limits.next')} data-limit-next onClick={() => cmd({ Measure: 'NextFail' })}>▶</button>
          <Show when={v().fail}>
            <span class="small">{v().fail}</span>
          </Show>
          <Show when={v().fails > 0}>
            <button data-export-fails onClick={() => cmd({ ExportTool: { table: 'LimitFails', format: 'Csv' } })}>{t('export.fails')}</button>
          </Show>
        </div>
        <Show when={v().scope === 'View' && v().fails_total > 0}>
          <Dim>{t('limits.whole_hint')}</Dim>
        </Show>
      </Show>
      {/* a row a line, then each line's own values: a name here goes to them */}
      <For each={(v()?.briefs ?? []) as Brief[]}>
        {(b) => (
          <table class="grid brief" data-brief>
            <thead>
              <tr><th /><For each={b.heads}>{(h) => <th>{h}</th>}</For></tr>
            </thead>
            <tbody>
              <For each={b.rows}>
                {(r) => (
                  <tr class="link" data-brief-line={r.name} onClick={(e) => e.currentTarget.closest('table')?.parentElement?.querySelector(`[data-stat-line="${CSS.escape(r.name)}"]`)?.scrollIntoView({ block: 'start' })}>
                    <td class={{ err: r.fail }}>{r.fail ? `${r.name} ×` : r.name}</td>
                    <For each={r.cells}>{(c) => <td>{c}</td>}</For>
                  </tr>
                )}
              </For>
            </tbody>
          </table>
        )}
      </For>
      <CustomForm />
      <For each={v()?.lines ?? []}>
        {(l: MeasureLine) => (
          <div class="stat-line" data-stat-line={l.name}>
            <h4 class={{ err: failed(l) }}>{l.analog ? `${l.name} ~` : l.name}{failed(l) ? '  ×' : ''}</h4>
            <Show when={l.custom}>
              {(c) => (
                <div class="row wrap" data-custom-row={l.name}>
                  <code class="dim small">{`${c().provider !== 'expr' ? `[${c().provider}] ` : ''}${c().expr}${c().each ? `  (${t('custom.each')} ${c().each})` : ''}`}</code>
                  <button
                    data-custom-edit
                    onClick={() => {
                      setForm({ name: l.name, expr: c().expr, unit: c().unit, each: c().each ?? '', provider: c().provider });
                      setFormOpen(true);
                    }}
                  >
                    {t('custom.edit')}
                  </button>
                  <button data-custom-remove title={t('custom.remove')} onClick={() => cmd({ Measure: { RemoveCustom: l.name } })}>×</button>
                </div>
              )}
            </Show>
            <LimitsEditor l={l} />
            <table class="kv">
              <tbody>
                <For each={l.values}>
                  {([k, x], i) => (
                    <tr>
                      <td>{k}</td>
                      <td>{x}</td>
                      <Show when={l.levels?.row === i()} fallback={<Verdict c={l.value_checks[i()]} />}>
                        {/* an analog line's levels: typed here, its own */}
                        <td>
                          <input class="row-levels" style={{ width: '9em' }} title={t('stats.levels_edit_hint')} value={l.levels!.text} onChange={(e) => cmd({ Measure: { LineLevelsText: { line: l.name, text: e.currentTarget.value } } })} />
                          <Show when={l.levels!.own}>
                            <button onClick={() => cmd({ Measure: { LineLevels: { line: l.name, levels: null } } })}>{t('stats.levels_drop')}</button>
                          </Show>
                        </td>
                      </Show>
                    </tr>
                  )}
                </For>
              </tbody>
            </table>
            <Show when={l.stats.length}>
              <table class="grid">
                <thead>
                  <tr><th /><For each={['stats.min', 'stats.mean', 'stats.max', 'stats.sd', 'stats.n', 'limits.col']}>{(k) => <th>{t(k)}</th>}</For></tr>
                </thead>
                <tbody>
                  <For each={l.stats}>
                    {(r) => (
                      <tr><td>{r.what}</td><td>{r.min}</td><td>{r.mean}</td><td>{r.max}</td><td>{r.sd}</td><td>{r.n}</td><Verdict c={r.check} /></tr>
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

/** An item of one's own as typed (kept in the panel while the tab lives), and whether its section is open. */
/** (`provider`: the one of the item taken from its row, kept as it is: the web app has only the expressions') */
const [form, setForm] = createSignal({ name: '', expr: '', unit: '', each: '', provider: 'expr' });
const [formOpen, setFormOpen] = createSignal(false);

/** An item of one's own to add, or to put in place of the one of its name (`MeasureCmd::Custom`): its name, unit,
 * expression and whether it is worked out once or on each cycle of a line (digital, then analog). */
function CustomForm() {
  const n = () => (st()?.tools?.measures?.setup?.custom ?? []).length;
  const set = (k: 'name' | 'expr' | 'unit' | 'each', x: string) => setForm({ ...form(), [k]: x });
  const keep = async () => {
    const f = form();
    const o = await cmd({ Measure: { Custom: { name: f.name.trim(), expr: f.expr.trim(), unit: f.unit.trim(), each: f.each || null, provider: f.provider } } });
    if (o.ok) setForm({ name: '', expr: '', unit: '', each: '', provider: 'expr' });
  };
  return (
    <details class="custom" data-custom-form open={formOpen()} onToggle={(e) => setFormOpen(e.currentTarget.open)}>
      <summary>{n() ? `${t('custom.title')} (${n()})` : t('custom.title')}</summary>
      <div class="row wrap">
        {t('custom.name')} <input data-custom="name" style={{ width: '7em' }} value={form().name} onInput={(e) => set('name', e.currentTarget.value)} />
        {t('custom.unit')} <input data-custom="unit" style={{ width: '4em' }} value={form().unit} onInput={(e) => set('unit', e.currentTarget.value)} />
        <select ref={holds(() => form().each)} data-custom="each" value={form().each} onChange={(e) => set('each', e.currentTarget.value)}>
          <option value="">{t('custom.once')}</option>
          <For each={[...(st()?.doc?.lines ?? []), ...(st()?.doc?.analog ?? [])] as string[]}>{(n) => <option value={n}>{`${t('custom.each')} ${n}`}</option>}</For>
        </select>
      </div>
      <div class="row wrap">
        {t('custom.expr')}{' '}
        <input data-custom="expr" class="mono" style={{ width: '22em' }} value={form().expr} onInput={(e) => set('expr', e.currentTarget.value)} onKeyDown={(e) => e.key === 'Enter' && !e.isComposing && keep()} />
        <button data-custom-keep onClick={keep}>{t('custom.set')}</button>
      </div>
      <Dim>{t('custom.hint')}</Dim>
    </details>
  );
}

interface RowCheck {
  quantity: string | null;
  limit: string;
  fail: boolean | null;
  failed: number;
  checked: number;
}
/** The lines of a kind at a glance (the core's `brief::Brief`). */
interface Brief {
  heads: string[];
  rows: { line: number; name: string; cells: string[]; fail: boolean }[];
}
interface MeasureLine {
  name: string;
  analog: boolean;
  values: [string, string][];
  value_checks: RowCheck[];
  stats: (Record<string, string> & { check: RowCheck })[];
  quantities: { quantity: string; what: string; shown: boolean; min: string; max: string }[];
  /** an analog line's levels: the row of `values` showing them, as typed, its own or every line's */
  levels: { row: number; text: string; own: boolean } | null;
  /** an item of one's own: its definition and why it was not worked out */
  custom: { expr: string; unit: string; unit_shown: string; each: string | null; provider: string; error: string | null } | null;
}
const failed = (l: MeasureLine) => [...l.value_checks, ...l.stats.map((r) => r.check)].some((c) => c?.fail === true);

/** A row's limit and its verdict: the limit, then ✓ or × with how many failed (nothing without a limit). */
function Verdict(p: { c: RowCheck | undefined }) {
  return (
    <td
      class={{ err: p.c?.fail === true, pass: p.c?.fail === false }}
      data-verdict={p.c?.fail === true ? 'fail' : p.c?.fail === false ? 'pass' : ''}
      title={p.c?.fail === null || p.c?.fail === undefined ? '' : `${t(p.c.fail ? 'limits.fail' : 'limits.pass')}: ${p.c.failed}/${p.c.checked}`}
    >
      {p.c?.fail === null || p.c?.fail === undefined ? '' : `${p.c.limit}  ${p.c.fail ? `× ${p.c.failed}` : '✓'}`}
    </td>
  );
}

/** A line's quantities shown and their limits, to set. */
function LimitsEditor(p: { l: MeasureLine }) {
  return (
    <details class="limits">
      <summary>{t('limits.edit')}</summary>
      <Dim>{t('limits.hint')}</Dim>
      <table class="grid">
        <thead>
          <tr><th>{t('limits.shown')}</th><th /><th>{t('limits.lo')}</th><th>{t('limits.hi')}</th><th /></tr>
        </thead>
        <tbody>
          <For each={p.l.quantities}>
            {(q) => {
              let lo!: HTMLInputElement;
              let hi!: HTMLInputElement;
              const set = () => cmd({ Measure: { LimitText: { line: p.l.name, quantity: q.quantity, min: lo.value, max: hi.value } } });
              return (
                <tr data-quantity={q.quantity}>
                  <td>
                    <input type="checkbox" checked={q.shown} onChange={(e) => cmd({ Measure: { Show: { line: p.l.name, quantity: q.quantity, on: e.currentTarget.checked } } })} />
                  </td>
                  <td>{q.what}</td>
                  <td><input ref={lo} data-limit-lo value={q.min} onKeyDown={(e) => e.key === 'Enter' && !e.isComposing && set()} /></td>
                  <td><input ref={hi} data-limit-hi value={q.max} onKeyDown={(e) => e.key === 'Enter' && !e.isComposing && set()} /></td>
                  <td>
                    <button data-limit-set onClick={set}>{t('limits.set')}</button>
                    <button onClick={() => cmd({ Measure: { Limit: { line: p.l.name, quantity: q.quantity, limit: null } } })}>{t('limits.clear')}</button>
                  </td>
                </tr>
              );
            }}
          </For>
        </tbody>
      </table>
    </details>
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
          <select ref={holds(() => p()?.line ?? '')} data-periods-line value={p()?.line ?? ''} onChange={(e) => cmd({ Periods: { Line: e.currentTarget.value || null } })}>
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
          <span class={{ warn: v().outliers > 0, dim: !v().outliers }}>{t('periods.outliers')}: {v().outliers}</span>
          <button title={t('periods.prev_outlier')} onClick={() => cmd({ Periods: 'PrevOutlier' })}>◀</button>
          <button title={t('periods.next_outlier')} onClick={() => cmd({ Periods: 'NextOutlier' })}>▶</button>
          <ExportButtons table="Periods" name="periods" />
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
                <tr class={{ sel: r.width === v().width }}>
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
              <button class={{ on: v().width === w }} onClick={() => cmd({ Periods: { Width: w } })}>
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

const EDGES: [string, string, string][] = [['Rising', '↑', 'delay.rising'], ['Falling', '↓', 'delay.falling'], ['Any', '↕', 'delay.any']];

/** The delay between two lines: line A and its edges to line B's next, the scope, a limit (setup / hold); the
 * statistics, the histogram, the rows (a click shows the delay, the cursors on its two edges). */
export function DelaysPanel() {
  const p = () => st()?.tools?.delays;
  const v = () => p()?.view;
  let lo!: HTMLInputElement;
  let hi!: HTMLInputElement;
  const setLimit = () => cmd({ Delays: { LimitText: { min: lo.value, max: hi.value } } });
  const secs = (x: number | null | undefined) => (x === null || x === undefined ? '' : secsText(x));
  const side = (k: 'From' | 'To', line: string | null, edge: string) => (
    <tr>
      <td>{t(k === 'From' ? 'delay.from' : 'delay.to')}</td>
      <td>
        <select ref={holds(() => line ?? '')} data-delay-line={k} value={line ?? ''} onChange={(e) => cmd({ Delays: { [k]: { line: e.currentTarget.value || null, edge } } })}>
          <option value="">–</option>
          <For each={st()?.doc?.lines ?? []}>{(n: string) => <option value={n}>{n}</option>}</For>
        </select>
      </td>
      <td>
        <For each={EDGES}>
          {([e, s, key]) => (
            <button class={{ on: edge === e }} data-delay-edge={`${k}:${e}`} title={t(key)} onClick={() => cmd({ Delays: { [k]: { line, edge: e } } })}>{s}</button>
          )}
        </For>
      </td>
    </tr>
  );
  return (
    <Show when={st()?.doc} fallback={<None />}>
      <table class="kv">
        <tbody>
          {side('From', p()?.from ?? null, p()?.from_edge ?? 'Rising')}
          {side('To', p()?.to ?? null, p()?.to_edge ?? 'Rising')}
        </tbody>
      </table>
      <div class="row wrap">
        <ScopeSelect name="delays" now={p()?.scope ?? 'Whole'} on={(s) => cmd({ Delays: { Scope: s } })} />
        <label>
          {t('periods.bins')}{' '}
          <input class="num" type="number" min="4" max="1024" value={p()?.bins ?? 64} onChange={(e) => cmd({ Delays: { Bins: Number(e.currentTarget.value) } })} />
        </label>
        <Show when={p()?.view}>
          <ExportButtons table="Delays" name="delays" />
        </Show>
      </div>
      <div class="row wrap">
        {t('delay.limit')}{' '}
        <input class="num" ref={lo} data-delay-lo placeholder={t('limits.lo')} value={secs(p()?.limit?.min)} onKeyDown={(e) => e.key === 'Enter' && setLimit()} />
        –
        <input class="num" ref={hi} data-delay-hi placeholder={t('limits.hi')} value={secs(p()?.limit?.max)} onKeyDown={(e) => e.key === 'Enter' && setLimit()} />
        <button data-delay-set onClick={setLimit}>{t('limits.set')}</button>
        <button onClick={() => cmd({ Delays: { Limit: null } })}>{t('limits.clear')}</button>
      </div>
      <Dim>{t('delay.hint')}</Dim>
      <Show when={!p()?.from || !p()?.to}>
        <Dim>{t('delay.pick')}</Dim>
      </Show>
      <Show when={p()?.busy}>
        <Dim>{t('stats.busy')}</Dim>
      </Show>
      <Show when={v()}>
        <div class="row wrap">
          <b>{v().title}</b>
          <span data-delay-rows={v().rows}>{t('periods.rows')}: {v().rows}</span>
          <Show when={v().unmatched}>
            <span class="dim">{t('delay.unmatched')}: {v().unmatched}</span>
          </Show>
          <span class={{ warn: v().outliers > 0, dim: !v().outliers }}>{t('periods.outliers')}: {v().outliers}</span>
          <button title={t('periods.prev_outlier')} onClick={() => cmd({ Delays: 'PrevOutlier' })}>◀</button>
          <button title={t('periods.next_outlier')} onClick={() => cmd({ Delays: 'NextOutlier' })}>▶</button>
        </div>
        <Show when={v().limit}>
          <div class="row wrap" data-delay-fails={v().fails}>
            <b class={{ err: v().fails > 0, pass: !v().fails }}>{t('delay.fails')} {v().limit}: {v().fails} {v().fails ? '×' : '✓'}</b>
            <button title={t('delay.prev_fail')} onClick={() => cmd({ Delays: 'PrevFail' })}>◀</button>
            <button title={t('delay.next_fail')} data-delay-next-fail onClick={() => cmd({ Delays: 'NextFail' })}>▶</button>
          </div>
        </Show>
        <Show when={v().truncated}>
          <p class="warn small">{t('periods.truncated')}</p>
        </Show>
        <table class="grid">
          <thead>
            <tr><For each={['stats.min', 'stats.mean', 'stats.max', 'periods.jitter', 'periods.pp', 'stats.n']}>{(k) => <th>{t(k)}</th>}</For></tr>
          </thead>
          <tbody>
            <tr><td>{v().min}</td><td>{v().mean}</td><td>{v().max}</td><td>{v().sd}</td><td>{v().pp}</td><td>{v().n}</td></tr>
          </tbody>
        </table>
        <Histogram v={v()} />
        <DelayRows n={v().rows} shown={p()?.shown ?? null} />
      </Show>
    </Show>
  );
}

/** Every delay as a row, only those in view asked for; a click shows it on the waveform. */
function DelayRows(p: { n: number; shown: number | null }) {
  let box!: HTMLDivElement;
  const [first, setFirst] = createSignal(0);
  const [rows, setRows] = createSignal<Record<string, unknown>[]>([]);
  const count = 40;
  createEffect(
    () => [st()?.tools?.delays?.view, p.shown, first()] as const,
    ([, , f]) => void delayRows(f, count).then(setRows),
  );
  createEffect(
    () => [p.shown, first()] as const,
    ([s, f]) => {
      if (s !== null && box && (s < f || s >= f + count - 4)) box.scrollTop = Math.max(0, s - 5) * ROW_H;
    },
  );
  return (
    <div class="prows" ref={box} onScroll={() => setFirst(Math.floor(box.scrollTop / ROW_H))}>
      <div style={{ height: `${(p.n + 1) * ROW_H}px`, position: 'relative' }}>
        <table class="grid" style={{ position: 'absolute', top: `${first() * ROW_H}px` }}>
          <thead>
            <tr><For each={['col.index', 'delay.from', 'delay.to', 'delay.delay']}>{(k) => <th>{t(k)}</th>}</For></tr>
          </thead>
          <tbody>
            <For each={rows()}>
              {(r) => (
                <tr class={['drow', { sel: !!r.shown }]} data-drow={r.row as number} onClick={() => cmd({ Delays: { Show: r.row } })}>
                  <td class={{ err: !!r.fail, warn: !r.fail && !!r.outlier }}>{r.row as number}</td>
                  <td>{r.from as string}</td>
                  <td>{r.to as string}</td>
                  <td class={{ err: !!r.fail, warn: !r.fail && !!r.outlier }}>{r.delay as string}</td>
                </tr>
              )}
            </For>
          </tbody>
        </table>
      </div>
    </div>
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
              class={['bar', { outlier: b.outlier }]}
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
  // asked again when the table, the scroll or the state changes
  createEffect(
    () => [st()?.tools?.periods?.view, p.shown, first()] as const,
    ([, , f]) => void periodRows(f, count).then(setRows),
  );
  createEffect(
    () => [p.shown, first()] as const,
    ([s, f]) => {
      if (s !== null && box && (s < f || s >= f + count - 4)) box.scrollTop = Math.max(0, s - 5) * ROW_H;
    },
  );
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
                  <tr class={['prow', { sel: !!r.shown }]} data-prow={r.row as number} onClick={() => cmd({ Periods: { Show: r.row } })}>
                    <td class={{ err: o.some((x) => x) }}>{r.row as number}</td>
                    <td>{r.start as string}</td>
                    <td class={{ err: o[0] }}>{r.period as string}</td>
                    <td class={{ err: o[1] }}>{r.high as string}</td>
                    <td class={{ err: o[2] }}>{r.low as string}</td>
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
/** A stage's lines: per line a level and an edge (`stage` null: the first, else a stage after it). */
function Terms(p: { terms: { line: string; level: string; edge: string }[]; stage: number | null }) {
  const term = (n: string) => p.terms.find((x) => x.line === n) ?? { level: 'X', edge: 'None' };
  const setTerm = (line: string, level: string, edge: string) =>
    cmd({ Pattern: p.stage === null ? { Term: { line, level, edge } } : { StageTerm: { stage: p.stage, line, level, edge } } });
  return (
    <table class="grid pattern" data-stage={p.stage === null ? 1 : p.stage + 2}>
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
                    <button class={{ on: term(n).level === l }} data-level={l} onClick={() => setTerm(n, l, term(n).edge)}>{s}</button>
                  )}
                </For>
              </td>
              <td>
                <For each={[['None', '–', ''], ['Rising', '↑', 'pattern.rising'], ['Falling', '↓', 'pattern.falling'], ['Any', '↕', 'pattern.either']]}>
                  {([e, s, k]) => (
                    <button class={{ on: term(n).edge === e }} data-edge={e} title={k ? t(k) : ''} onClick={() => setTerm(n, term(n).level, e)}>{s}</button>
                  )}
                </For>
              </td>
            </tr>
          )}
        </For>
      </tbody>
    </table>
  );
}

/** The stages after the first: each its time after the stage before (empty: at any time later) and its lines. */
function Stages() {
  const stages = () => (st()?.tools?.pattern?.stages ?? []) as { pattern: { terms: { line: string; level: string; edge: string }[] }; within: number | null }[];
  return (
    <>
      <For each={stages()}>
        {(s, k) => (
          <div class="stage" data-pattern-stage={k() + 2}>
            <div class="row wrap">
              <b>{t('pattern.stage')} {k() + 2}</b>
              {t('pattern.within')}{' '}
              <input
                class="num"
                data-within={k()}
                placeholder={t('pattern.any_time')}
                value={s.within === null ? '' : secsText(s.within)}
                onChange={(e) => {
                  const v = e.currentTarget.value.trim();
                  const w = v ? parseSecs(v) : null;
                  if (v && (w === null || w <= 0)) return;
                  cmd({ Pattern: { StageWithin: { stage: k(), within: w } } });
                }}
              />
              <button title={t('pattern.remove_stage')} onClick={() => cmd({ Pattern: { RemoveStage: k() } })}>×</button>
            </div>
            <Terms terms={s.pattern.terms} stage={k()} />
            <BusRow stage={k()} now={(s.pattern as { bus?: { source: unknown; cmp: Record<string, unknown> } }).bus ?? null} />
            <AnalogRow stage={k()} now={(s.pattern as { analog?: AnalogCond }).analog ?? null} />
          </div>
        )}
      </For>
      <div class="row wrap">
        <button data-add-stage onClick={() => cmd({ Pattern: 'AddStage' })}>{t('pattern.add_stage')}</button>
        <Show when={stages().length}>
          <Dim>{t('pattern.stages_hint')}</Dim>
        </Show>
      </div>
    </>
  );
}

export function PatternPanel() {
  const ps = () => st()?.tools?.pattern;
  const width = () => ps()?.pattern?.width ?? null;
  const ofValue = () => {
    const w = width();
    if (!w) return '';
    if (w.of === 'Gap') return 'gap';
    if (w.of === 'Idle') return 'idle';
    return w.of.Period !== undefined ? `period:${w.of.Period}` : `pulse:${w.of.Pulse}`;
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
      <Terms terms={ps()?.pattern?.terms ?? []} stage={null} />
      <BusRow stage={null} now={ps()?.pattern?.bus ?? null} />
      <AnalogRow stage={null} now={ps()?.pattern?.analog ?? null} />
      <div class="row wrap">
        {t('pattern.width')}{' '}
        <select ref={holds(() => ofValue())}
          data-width-of
          value={ofValue()}
          onChange={(e) => {
            const v = e.currentTarget.value;
            if (!v) return setWidth(null);
            if (v === 'gap') return setWidth({ ...base(), of: 'Gap' });
            // a dropout is longer than its time
            if (v === 'idle') return setWidth({ ...base(), of: 'Idle', cmp: 'Gt' });
            if (v.startsWith('period:')) return setWidth({ ...base(), of: { Period: v.slice(7) } });
            setWidth({ ...base(), of: { Pulse: v.slice(6) } });
          }}
        >
          <option value="">{t('pattern.width_none')}</option>
          <For each={st()?.doc?.lines ?? []}>{(n: string) => <option value={`pulse:${n}`}>{`${t('pattern.pulse_of')} ${n}`}</option>}</For>
          <For each={st()?.doc?.lines ?? []}>{(n: string) => <option value={`period:${n}`}>{`${t('pattern.period_of')} ${n}`}</option>}</For>
          <option value="gap">{t('pattern.gap')}</option>
          <option value="idle">{t('pattern.idle')}</option>
        </select>
        <Show when={width()}>
          <For each={width().of === 'Idle' ? [['Gt', 'pattern.gt']] : [['Gt', 'pattern.gt'], ['Lt', 'pattern.lt'], ['Between', 'pattern.between']]}>
            {([c, k]) => (
              <button class={{ on: width().cmp === c }} data-cmp={c} onClick={() => setWidth({ ...width(), cmp: c })}>{t(k)}</button>
            )}
          </For>
          <input class="num" data-width-a value={a() ?? secsText(width().a)} onInput={(e) => setA(e.currentTarget.value)} onChange={commitAB} onKeyDown={(e) => e.key === 'Enter' && commitAB()} />
          <Show when={width().cmp === 'Between'}>
            –
            <input class="num" data-width-b value={b() ?? secsText(width().b)} onInput={(e) => setB(e.currentTarget.value)} onChange={commitAB} onKeyDown={(e) => e.key === 'Enter' && commitAB()} />
          </Show>
        </Show>
      </div>
      <Stages />
      <div class="row">
        <button class="primary" data-pattern-run onClick={() => cmd({ Pattern: 'Run' })}>{t('pattern.search')}</button>
        <button onClick={() => cmd({ Pattern: 'Clear' })}>{t('pattern.clear')}</button>
        <Show when={ps()?.count}>
          <ExportButtons table="PatternHits" name="pattern" />
        </Show>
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
              <button data-pattern-mark disabled={(ps()?.count ?? 0) > 1000} onClick={() => cmd({ Pattern: 'Mark' })}>{t('pattern.mark')}</button>
            </Show>
          </Show>
        </Show>
      </div>
    </Show>
  );
}

const WINDOWS: [string, string][] = [['Rect', 'spectrum.win_rect'], ['Hann', 'spectrum.win_hann'], ['Hamming', 'spectrum.win_hamming'], ['Blackman', 'spectrum.win_blackman'], ['FlatTop', 'spectrum.win_flattop']];

/** The spectrum of an analog line: its line, window and scope, dB or not, the pieces put together (their mean or
 *  most), the plot with the level under the pointer and the two markers (a click puts the first, Shift+click or a
 *  right click the second), the peak (at its bin and between bins), the markers' levels and difference. Worked out
 *  while this panel is shown (it follows the view while nothing is selected). */
export function SpectrumPanel() {
  keepOn('Spectrum', () => st()?.tools?.spectrum);
  const p = () => st()?.tools?.spectrum;
  const v = () => p()?.view;
  const [hover, setHover] = createSignal<number | null>(null);
  const W = 512;
  const H = 200;
  const y = (x: number) => {
    const [lo, hi] = v().range;
    return (1 - Math.min(1, Math.max(0, (x - lo) / (hi - lo || 1)))) * H;
  };
  // the line in runs: a column with no value (null: a phase too low to read) breaks it
  const runs = () => {
    const out: string[] = [];
    let run: string[] = [];
    (v()?.cols ?? []).forEach((c: number | null, i: number) => {
      if (c === null || !Number.isFinite(c)) {
        if (run.length) out.push(run.join(' '));
        run = [];
      } else run.push(`${i + 0.5},${y(c).toFixed(1)}`);
    });
    if (run.length) out.push(run.join(' '));
    return out.map((r) => (r.includes(' ') ? r : `${r} ${r}`));
  };
  // across the plot (0 to 1) and back: linear from 0 Hz, or logarithmic from the first bin (the core's FreqAxis)
  const uOf = (f: number) => {
    const a = v().axis;
    const u = a.log ? Math.log(Math.max(f, a.lo) / a.lo) / Math.log(a.hi / a.lo) : (f - a.lo) / (a.hi - a.lo);
    return Number.isFinite(u) ? Math.min(1, Math.max(0, u)) : 0;
  };
  const fAt = (u: number) => {
    const a = v().axis;
    const x = Math.min(1, Math.max(0, u));
    return a.log ? a.lo * Math.pow(a.hi / a.lo, x) : a.lo + (a.hi - a.lo) * x;
  };
  const tip = () => {
    const i = hover();
    if (i === null || !v()) return null;
    const f = fAt((i + 0.5) / v().cols.length);
    const fs = f >= 1e6 ? `${(f / 1e6).toFixed(4)} MHz` : f >= 1e3 ? `${(f / 1e3).toFixed(4)} kHz` : `${f.toFixed(3)} Hz`;
    const c = v().cols[i];
    if (c === null || !Number.isFinite(c)) return `${fs}: –`;
    return `${fs}: ${c.toFixed(p()?.phase ? 1 : p()?.db ? 1 : 4)} ${v().unit}`;
  };
  return (
    <Show when={st()?.doc} fallback={<None />}>
      <div class="row wrap">
        <label>
          {t('spectrum.line')}{' '}
          <select ref={holds(() => p()?.line ?? '')} data-spectrum-line value={p()?.line ?? ''} onChange={(e) => cmd({ Spectrum: { Line: e.currentTarget.value || null } })}>
            <For each={p()?.lines ?? []}>{(n: string) => <option value={n}>{n}</option>}</For>
          </select>
        </label>
        <label>
          {t('spectrum.window')}{' '}
          <select data-spectrum-window value={p()?.window ?? 'Hann'} onChange={(e) => cmd({ Spectrum: { Window: e.currentTarget.value } })}>
            <For each={WINDOWS}>{([w, k]) => <option value={w}>{t(k)}</option>}</For>
          </select>
        </label>
        <ScopeSelect name="spectrum" now={p()?.scope ?? 'Selection'} on={(s) => cmd({ Spectrum: { Scope: s } })} />
        <label>
          <input type="checkbox" data-spectrum-db checked={!!p()?.db} onChange={(e) => cmd({ Spectrum: { Db: e.currentTarget.checked } })} /> {t('spectrum.db')}
        </label>
        <label>
          {t('spectrum.segments')}{' '}
          <input
            type="number"
            data-spectrum-segments
            min="1"
            max="1024"
            style={{ width: '5em' }}
            value={p()?.segments ?? 1}
            onChange={(e) => {
              const n = Math.round(Number(e.currentTarget.value));
              if (n >= 1 && n <= 1024) cmd({ Spectrum: { Segments: n } });
            }}
          />
        </label>
        <label>
          <input type="checkbox" data-spectrum-hold checked={!!p()?.max_hold} onChange={(e) => cmd({ Spectrum: { MaxHold: e.currentTarget.checked } })} />{' '}
          {t('spectrum.max_hold')}
        </label>
        <label>
          <input type="checkbox" data-spectrum-overlap checked={!!p()?.overlap} onChange={(e) => cmd({ Spectrum: { Overlap: e.currentTarget.checked } })} />{' '}
          {t('spectrum.overlap')}
        </label>
        <label>
          <input type="checkbox" data-spectrum-log checked={!!p()?.log_freq} onChange={(e) => cmd({ Spectrum: { LogFreq: e.currentTarget.checked } })} />{' '}
          {t('spectrum.log_freq')}
        </label>
        <label>
          <input type="checkbox" data-spectrum-phase checked={!!p()?.phase} onChange={(e) => cmd({ Spectrum: { Phase: e.currentTarget.checked } })} />{' '}
          {t('spectrum.phase')}
        </label>
        <label>
          <input type="checkbox" data-spectrum-persist checked={!!p()?.hold} onChange={(e) => cmd({ Spectrum: { Hold: e.currentTarget.checked } })} />{' '}
          {t('spectrum.hold')}
        </label>
        <Show when={p()?.hold}>
          <button class="small" data-spectrum-hold-clear onClick={() => cmd({ Spectrum: 'ClearHold' })}>
            {t('spectrum.hold_clear')}
          </button>
        </Show>
      </div>
      <Show when={v()} fallback={<Dim>{t('spectrum.none')}</Dim>}>
        <div class="row wrap">
          <span data-spectrum-n={v().n}>
            {t('spectrum.samples')}: {v().n} ({v().nfft} FFT)
          </span>
          <span>
            {t('spectrum.bin')}: {v().bin}
          </span>
          <b data-spectrum-peak>
            {t('spectrum.peak')}: {v().peak}
          </b>
          <span data-spectrum-fine>
            {t('spectrum.fine')}: {v().fine}
          </span>
          <Show when={v().segments > 1}>
            <span data-spectrum-pieces>
              {v().segments} × {v().n}
              {v().overlap ? ' (50 %)' : ''}
            </span>
          </Show>
          <Show when={v().held > 0}>
            <span data-spectrum-held={v().held}>
              {t('spectrum.held')}: {v().held}
            </span>
          </Show>
          <Show when={p()?.phase}>
            <span data-spectrum-peak-phase>
              {t('spectrum.peak_phase')}: {v().peak_phase}
            </span>
          </Show>
        </div>
        <div class="row wrap">
          <For each={[0, 1]}>
            {(k) => (
              <span>
                {t(k === 0 ? 'spectrum.marker_a' : 'spectrum.marker_b')}: <span data-spectrum-marker={k}>{v().markers[k]}</span>
                <Show when={p()?.phase && v().marker_set[k]}>
                  <span data-spectrum-marker-phase={k}>, {v().marker_phase[k]}</span>
                </Show>{' '}
                <button class="small" data-spectrum-at-peak={k} onClick={() => cmd({ Spectrum: { MarkerAtPeak: k } })}>
                  {t('spectrum.at_peak')}
                </button>
                <Show when={v().marker_set[k]}>
                  <button class="small" onClick={() => cmd({ Spectrum: { Marker: { which: k, freq: null } } })}>
                    ×
                  </button>
                </Show>
              </span>
            )}
          </For>
          <b data-spectrum-delta>{v().delta}</b>
        </div>
        <Show when={v().truncated}>
          <p class="warn small">{t('spectrum.truncated')}</p>
        </Show>
        <div class="spectrum">
          <svg
            viewBox={`0 0 ${W} ${H}`}
            preserveAspectRatio="none"
            onPointerMove={(e) => {
              const r = e.currentTarget.getBoundingClientRect();
              setHover(Math.min(v().cols.length - 1, Math.max(0, Math.floor(((e.clientX - r.left) / r.width) * v().cols.length))));
            }}
            onPointerLeave={() => setHover(null)}
            onPointerDown={(e) => {
              if (e.button !== 0 && e.button !== 2) return;
              const r = e.currentTarget.getBoundingClientRect();
              const f = fAt((e.clientX - r.left) / r.width);
              cmd({ Spectrum: { Marker: { which: e.button === 2 || e.shiftKey ? 1 : 0, freq: f } } });
            }}
            onContextMenu={(e) => e.preventDefault()}
          >
            <For each={v().grid}>{(g: { at: number }) => <line class="grid" x1="0" x2={W} y1={y(g.at)} y2={y(g.at)} />}</For>
            <For each={runs()}>{(pts: string) => <polyline points={pts} />}</For>
            <Show when={v().axis.log}>
              <For each={v().freqs.filter((q: { u: number }) => q.u > 0 && q.u < 1)}>
                {(q: { u: number }) => <line class="grid" x1={q.u * W} x2={q.u * W} y1="0" y2={H} />}
              </For>
            </Show>
            <Show when={hover() !== null}>
              <line class="hover" x1={hover()! + 0.5} x2={hover()! + 0.5} y1="0" y2={H} />
            </Show>
            <For each={[0, 1]}>
              {(k) => (
                <Show when={p()?.marker_at?.[k] != null}>
                  <line class="marker" data-spectrum-mline={k} x1={uOf(p()!.marker_at[k]) * W} x2={uOf(p()!.marker_at[k]) * W} y1="0" y2={H} />
                </Show>
              )}
            </For>
          </svg>
          <div class="levels">
            <For each={v().grid}>{(g: { at: number; text: string }) => <span style={{ top: `${(y(g.at) / H) * 100}%` }}>{g.text}</span>}</For>
          </div>
        </div>
        <div class="freqs" data-spectrum-freqs>
          <For each={v().freqs}>
            {(q: { u: number; text: string }) => (
              <span
                class="dim small"
                style={{ left: `${q.u * 100}%`, transform: q.u <= 0 ? 'none' : q.u >= 1 ? 'translateX(-100%)' : 'translateX(-50%)' }}
              >
                {q.text}
              </span>
            )}
          </For>
        </div>
        <Show when={p()?.phase}>
          <p class="dim small">{t('spectrum.phase_hint')}</p>
        </Show>
        <div class="small" data-spectrum-tip>
          {tip() ?? ' '}
        </div>
      </Show>
      <Dim>{t('spectrum.hint')}</Dim>
      <Dim>{t('spectrum.marker_hint')}</Dim>
    </Show>
  );
}

/** One analog line against another (XY): its X and Y lines (swapped by a button) and scope, the points' count and
 *  each line's range, the points joined on a square (the core gives them as a path). Worked out while this panel is
 *  shown (it follows the view while nothing is selected). */
export function XyPanel() {
  keepOn('Xy', () => st()?.tools?.xy);
  const p = () => st()?.tools?.xy;
  const v = () => p()?.view;
  const S = 1000;
  // a press on the square puts cursor A (on the press: the square drawn again under a click can lose it), a right click
  // or a press with Shift cursor B: on the point nearest it, else
  // where it is (the core decides, `CursorAt`)
  const place = (e: MouseEvent, which: number) => {
    const svg = (e.target as Element | null)?.closest('svg');
    if (!svg) return;
    const r = svg.getBoundingClientRect();
    if (r.width <= 0 || r.height <= 0) return;
    cmd({ Xy: { CursorAt: { which, u: (e.clientX - r.left) / r.width, w: 1 - (e.clientY - r.top) / r.height } } });
  };
  return (
    <Show when={st()?.doc} fallback={<None />}>
      <div class="row wrap">
        <For each={[['X', 'x', 'xy.x'] as const, ['Y', 'y', 'xy.y'] as const]}>
          {([kind, key, label]) => (
            <label>
              {t(label)}{' '}
              <select ref={holds(() => p()?.[key] ?? '')} data-xy-line={key} value={p()?.[key] ?? ''} onChange={(e) => cmd({ Xy: { [kind]: e.currentTarget.value || null } })}>
                <For each={p()?.lines ?? []}>{(n: string) => <option value={n}>{n}</option>}</For>
              </select>
            </label>
          )}
        </For>
        <button class="small" data-xy-swap title={t('xy.swap')} aria-label={t('xy.swap')} onClick={() => cmd({ Xy: 'Swap' })}>
          ⇄
        </button>
        <ScopeSelect name="xy" now={p()?.scope ?? 'Selection'} on={(s) => cmd({ Xy: { Scope: s } })} />
        <label>
          <input type="checkbox" data-xy-time-color checked={!!p()?.time_color} onChange={(e) => cmd({ Xy: { TimeColor: e.currentTarget.checked } })} />{' '}
          {t('xy.time_color')}
        </label>
        <Show when={(p()?.cursors ?? []).some((c: unknown) => c != null)}>
          <button
            class="small"
            data-xy-clear
            onClick={() => {
              cmd({ Xy: { Cursor: { which: 0, at: null } } });
              cmd({ Xy: { Cursor: { which: 1, at: null } } });
            }}
          >
            {t('xy.cursors_clear')}
          </button>
        </Show>
      </div>
      <Show when={v()} fallback={<Dim>{t('xy.none')}</Dim>}>
        <div class="row wrap">
          <span data-xy-points={v().points}>
            {t('xy.points')}: {v().points} / {v().n} {t('xy.of_samples')}
          </span>
          <For each={v().ranges}>{(r: string) => <span>{r}</span>}</For>
        </div>
        <div class="xy">
          <svg
            viewBox={`0 0 ${S} ${S}`}
            preserveAspectRatio="none"
            onPointerDown={(e) => e.button === 0 && place(e, e.shiftKey ? 1 : 0)}
            onContextMenu={(e) => {
              e.preventDefault();
              place(e, 1);
            }}
          >
            <For each={[0.25, 0.5, 0.75]}>
              {(f) => (
                <>
                  <line class="grid" x1="0" x2={S} y1={f * S} y2={f * S} />
                  <line class="grid" x1={f * S} x2={f * S} y1="0" y2={S} />
                </>
              )}
            </For>
            <Show when={(v().pieces ?? []).length > 0} fallback={<path d={v().path} />}>
              <For each={v().pieces}>{(q: { d: string; color: string }) => <path d={q.d} style={{ stroke: q.color }} />}</For>
            </Show>
            <For each={v().cursors ?? []}>
              {(c: [number, number] | null, i) => (
                <Show when={c}>
                  <g class={i() === 0 ? 'cur-a' : 'cur-b'} data-xy-cursor={i() === 0 ? 'A' : 'B'}>
                    <line x1="0" x2={S} y1={c![1]} y2={c![1]} />
                    <line x1={c![0]} x2={c![0]} y1="0" y2={S} />
                  </g>
                </Show>
              )}
            </For>
          </svg>
        </div>
        <Show when={(v().pieces ?? []).length > 0}>
          <div class="row xy-legend">
            <span>{v().times[0]}</span>
            <i style={{ background: `linear-gradient(to right, ${(p()?.colors ?? []).join(', ')})` }} />
            <span>{v().times[1]}</span>
          </div>
        </Show>
        <For each={v().read ?? []}>{(r: string) => <div data-xy-read>{r}</div>}</For>
      </Show>
      <Dim>{t('xy.hint')}</Dim>
    </Show>
  );
}

/** The persistence panels shown, each one's grid asked for again (`refit`). */
const persistPanels = new Set<() => void>();

/** An analog line's periods over each other (persistence): its line, scope and periods a sweep, the sweeps' count, a
 *  period and the line's range, and the grid drawn on a canvas, each cell's brightness (the core gives them as
 *  base64) in the accent colour, the crossing at the middle. Worked out while this panel is shown. */
export function PersistPanel() {
  keepOn('Persist', () => st()?.tools?.persist);
  const p = () => st()?.tools?.persist;
  const v = () => p()?.view;
  // a cell a pixel or so: the grid asked for as large as the panel draws it (the core rounds it up), so the canvas is
  // not stretched into steps; asked again only when that changes
  let asked = '';
  let size: { width: number; height: number } | null = null;
  const fit = new ResizeObserver((es) => {
    const r = es[es.length - 1]?.contentRect;
    const d = window.devicePixelRatio || 1;
    if (!r || r.width <= 0 || r.height <= 0) return;
    const [width, height] = [r.width * d, r.height * d];
    size = { width, height };
    const key = `${Math.ceil(width / 32)}x${Math.ceil(height / 32)}`;
    if (key === asked) return;
    asked = key;
    cmd({ Persist: { GridFor: size } });
  });
  // another panel of it gone (one drawn for a picture, at its own size): this one's size asked for again
  const refit = () => {
    if (size) cmd({ Persist: { GridFor: size } });
  };
  persistPanels.add(refit);
  onCleanup(() => {
    fit.disconnect();
    persistPanels.delete(refit);
    for (const f of persistPanels) f();
  });
  // a polygon of the mask being drawn: its corners so far (across the sweep 0 to 1, a value), null while none is
  const [drawing, setDrawing] = createSignal<[number, number][] | null>(null);
  const corner = (e: MouseEvent) => {
    const d = drawing();
    const w = v();
    if (!d || !w || d.length >= 256) return;
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const x = Math.min(Math.max((e.clientX - r.left) / r.width, 0), 1);
    const y = (e.clientY - r.top) / r.height;
    setDrawing([...d, [x, w.hi - y * (w.hi - w.lo)]]);
  };
  const close = () => {
    const d = drawing();
    setDrawing(null);
    if (d && d.length >= 3) cmd({ Persist: { Mask: { AddPolygon: d } } });
  };
  // a polygon's corner being dragged: which, and where on the grid (0 to 1 across and down) it is now; sent as a
  // value when it is let go. Followed on the handle's window (the handles are made again with each state, so one
  // under the pointer may be gone before it is let go)
  const [moving, setMoving] = createSignal<{ poly: number; corner: number; x: number; y: number } | null>(null);
  // a finger held still on a corner (half a second within 8 px) takes it away, as a right click does (a touch screen
  // has no right button; the browser's own long-press menu, where it has one, then does nothing more)
  let longAt = 0;
  const remove = (poly: number, corner: number) => cmd({ Persist: { Mask: { RemoveCorner: { polygon: poly, corner } } } });
  const grab = (e: PointerEvent, poly: number, corner: number) => {
    if (e.button !== 0 || drawing()) return;
    e.preventDefault();
    e.stopPropagation();
    const el = e.currentTarget as HTMLElement;
    const grid = el.parentElement as HTMLElement;
    const win = el.ownerDocument.defaultView ?? window;
    const [x0, y0] = [e.clientX, e.clientY];
    let held: ReturnType<typeof setTimeout> | undefined;
    if (e.pointerType === 'touch')
      held = setTimeout(() => {
        win.removeEventListener('pointermove', drag);
        win.removeEventListener('pointerup', drop);
        win.removeEventListener('pointercancel', drop);
        setMoving(null);
        // (the browser's own long press may have come first: one corner a press)
        if (performance.now() - longAt < 1500) return;
        longAt = performance.now();
        remove(poly, corner);
      }, 500);
    const on = (ev: PointerEvent) => {
      const r = grid.getBoundingClientRect();
      return [Math.min(Math.max((ev.clientX - r.left) / r.width, 0), 1), Math.min(Math.max((ev.clientY - r.top) / r.height, 0), 1)];
    };
    const [x, y] = on(e);
    setMoving({ poly, corner, x, y });
    const drag = (ev: PointerEvent) => {
      if (held !== undefined && Math.hypot(ev.clientX - x0, ev.clientY - y0) > 8) {
        clearTimeout(held);
        held = undefined;
      }
      const [x, y] = on(ev);
      setMoving({ poly, corner, x, y });
    };
    const drop = (ev: PointerEvent) => {
      clearTimeout(held);
      win.removeEventListener('pointermove', drag);
      win.removeEventListener('pointerup', drop);
      win.removeEventListener('pointercancel', drop);
      const [x, y] = on(ev);
      const w = v();
      setMoving(null);
      if (w && ev.type === 'pointerup') cmd({ Persist: { Mask: { MoveCorner: { polygon: poly, corner, to: [x, w.hi - y * (w.hi - w.lo)] } } } });
    };
    win.addEventListener('pointermove', drag);
    win.addEventListener('pointerup', drop);
    win.addEventListener('pointercancel', drop);
  };
  // on the grid, not at a corner (their handles take their own): a click on an edge adds a corner there, a drag
  // inside a polygon moves it whole (with Ctrl or ⌘, a copy), its outline followed until it is let go
  const [shifting, setShifting] = createSignal<{ poly: number; dx: number; dy: number } | null>(null);
  const press = (e: PointerEvent) => {
    const w = v();
    const cs: [number, number][][] = w?.mask?.corners ?? [];
    if (e.button !== 0 || drawing() || !w || !cs.length) return;
    const grid = e.currentTarget as HTMLElement;
    const r = grid.getBoundingClientRect();
    const x = (e.clientX - r.left) / r.width;
    const y = (e.clientY - r.top) / r.height;
    const value = (y: number) => w.hi - y * (w.hi - w.lo);
    // the nearest edge within 6 px
    let edge: [number, number, number] | null = null;
    cs.forEach((c, i) =>
      c.forEach((a, j) => {
        const b = c[(j + 1) % c.length];
        const [ax, ay, bx, by] = [a[0] * r.width, a[1] * r.height, b[0] * r.width, b[1] * r.height];
        const [px, py] = [x * r.width, y * r.height];
        const l2 = (bx - ax) ** 2 + (by - ay) ** 2;
        const t = l2 > 0 ? Math.min(Math.max(((px - ax) * (bx - ax) + (py - ay) * (by - ay)) / l2, 0), 1) : 0;
        const d = Math.hypot(ax + t * (bx - ax) - px, ay + t * (by - ay) - py);
        if (d <= 6 && (!edge || d < edge[2])) edge = [i, j, d];
      }),
    );
    const hit = edge as [number, number, number] | null;
    if (hit) {
      e.preventDefault();
      const [polygon, after] = hit;
      cmd({ Persist: { Mask: { InsertCorner: { polygon, after, at: [Math.min(Math.max(x, 0), 1), value(y)] } } } });
      return;
    }
    // inside a polygon (even-odd, the last drawn on top)
    const inside = (c: [number, number][]) => {
      let a = false;
      for (let i = 0, j = c.length - 1; i < c.length; j = i++) {
        const [xi, yi] = c[i];
        const [xj, yj] = c[j];
        if (yi > y !== yj > y && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi) a = !a;
      }
      return a;
    };
    let poly = -1;
    cs.forEach((c, i) => {
      if (inside(c)) poly = i;
    });
    if (poly < 0) return;
    e.preventDefault();
    const win = grid.ownerDocument.defaultView ?? window;
    const at = (ev: PointerEvent) => {
      const r = grid.getBoundingClientRect();
      return [(ev.clientX - r.left) / r.width - x, (ev.clientY - r.top) / r.height - y];
    };
    setShifting({ poly, dx: 0, dy: 0 });
    const drag = (ev: PointerEvent) => {
      const [dx, dy] = at(ev);
      setShifting({ poly, dx, dy });
    };
    const drop = (ev: PointerEvent) => {
      win.removeEventListener('pointermove', drag);
      win.removeEventListener('pointerup', drop);
      const [dx, dy] = at(ev);
      setShifting(null);
      if (dx === 0 && dy === 0) return;
      const by = [dx, -dy * (w.hi - w.lo)];
      cmd({ Persist: { Mask: ev.ctrlKey || ev.metaKey ? { CopyPolygon: { polygon: poly, by } } : { MovePolygon: { polygon: poly, by } } } });
    };
    win.addEventListener('pointermove', drag);
    win.addEventListener('pointerup', drop);
  };
  // the polygon being dragged whole where it would go, on the grid's SVG
  const shifted = () => {
    const w = v();
    const s = shifting();
    const c: [number, number][] | undefined = w?.mask?.corners?.[s?.poly ?? -1];
    if (!w || !s || !c) return '';
    return c.map(([x, y], i) => `${i ? 'L' : 'M'}${((x + s.dx) * w.cols).toFixed(1)} ${Math.round((y + s.dy) * 1000)}`).join('') + 'Z';
  };
  // a copy of a polygon put beside it: a twentieth of the sweep to the right, else to the left
  const copyShift = (c: [number, number][]) => (Math.max(...c.map((p) => p[0])) + 0.05 <= 1 ? 0.05 : -0.05);
  // the corners drawn so far on the grid's SVG (its columns across, 1000 down)
  const drawn = () => {
    const w = v();
    const d = drawing();
    if (!w || !d) return '';
    return d.map(([x, y], i) => `${i ? 'L' : 'M'}${(x * w.cols).toFixed(1)} ${Math.round(((w.hi - y) / (w.hi - w.lo)) * 1000)}`).join('');
  };
  let canvas: HTMLCanvasElement | undefined;
  // the samples outside the mask's band, in the failing colour, over the sweeps
  let fails: HTMLCanvasElement | undefined;
  createEffect(
    () => v(),
    (w) => {
      if (!w || !fails) return;
      fails.width = w.cols;
      fails.height = w.rows;
      const g = fails.getContext('2d');
      if (!g) return;
      g.clearRect(0, 0, w.cols, w.rows);
      if (!w.mask?.fails) return;
      const hex = getComputedStyle(fails).getPropertyValue('--err').trim();
      const m = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(hex);
      const [r, gr, b] = m ? [1, 2, 3].map((i) => parseInt(m[i], 16)) : [255, 80, 80];
      const shades = Uint8Array.from(atob(w.mask.fails), (c) => c.charCodeAt(0));
      const img = g.createImageData(w.cols, w.rows);
      for (let i = 0; i < shades.length; i++) {
        img.data[4 * i] = r;
        img.data[4 * i + 1] = gr;
        img.data[4 * i + 2] = b;
        img.data[4 * i + 3] = shades[i];
      }
      g.putImageData(img, 0, 0);
    },
  );
  createEffect(
    () => v(),
    (w) => {
      if (!w || !canvas) return;
      canvas.width = w.cols;
      canvas.height = w.rows;
      const g = canvas.getContext('2d');
      if (!g) return;
      const hex = getComputedStyle(canvas).getPropertyValue('--accent').trim();
      const m = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(hex);
      const [r, gr, b] = m ? [1, 2, 3].map((i) => parseInt(m[i], 16)) : [255, 209, 74];
      const shades = Uint8Array.from(atob(w.shades), (c) => c.charCodeAt(0));
      const img = g.createImageData(w.cols, w.rows);
      for (let i = 0; i < shades.length; i++) {
        img.data[4 * i] = r;
        img.data[4 * i + 1] = gr;
        img.data[4 * i + 2] = b;
        img.data[4 * i + 3] = shades[i];
      }
      g.putImageData(img, 0, 0);
    },
  );
  return (
    <Show when={st()?.doc} fallback={<None />}>
      <div class="row wrap">
        <label>
          {t('persist.line')}{' '}
          <select ref={holds(() => p()?.line ?? '')} data-persist-line value={p()?.line ?? ''} onChange={(e) => cmd({ Persist: { Line: e.currentTarget.value || null } })}>
            <For each={p()?.lines ?? []}>{(n: string) => <option value={n}>{n}</option>}</For>
          </select>
        </label>
        <ScopeSelect name="persist" now={p()?.scope ?? 'Selection'} on={(s) => cmd({ Persist: { Scope: s } })} />
        <label>
          {t('persist.periods')}{' '}
          <input
            type="number"
            min="1"
            max="16"
            data-persist-periods
            value={p()?.periods ?? 2}
            onChange={(e) => {
              const n = Number(e.currentTarget.value);
              if (Number.isInteger(n) && n >= 1 && n <= 16) cmd({ Persist: { Periods: n } });
            }}
          />
        </label>
        <label>
          {t('persist.y')}{' '}
          <select data-persist-y value={p()?.y ?? 'Range'} onChange={(e) => cmd({ Persist: { Y: e.currentTarget.value } })}>
            <option value="Range">{t('persist.y_range')}</option>
            <option value="Lane">{t('persist.y_lane')}</option>
          </select>
        </label>
      </div>
      <div class="row wrap">
        <label>
          {t('persist.slope')}{' '}
          <select data-persist-slope value={p()?.slope ?? 'Rising'} onChange={(e) => cmd({ Persist: { Slope: e.currentTarget.value } })}>
            <option value="Rising">{t('persist.rising')}</option>
            <option value="Falling">{t('persist.falling')}</option>
          </select>
        </label>
        <label>
          {t('persist.level')}{' '}
          <input
            data-persist-level
            size="8"
            placeholder={t('persist.level_auto')}
            value={p()?.level ?? ''}
            onChange={(e) => cmd({ Persist: { LevelText: e.currentTarget.value } })}
          />
        </label>
        <label>
          {t('persist.holdoff')}{' '}
          <input
            data-persist-holdoff
            size="8"
            placeholder={t('persist.holdoff_none')}
            value={p()?.holdoff ?? ''}
            onChange={(e) => cmd({ Persist: { HoldoffText: e.currentTarget.value } })}
          />
        </label>
      </div>
      <div class="row wrap">
        <label>
          <input type="checkbox" data-mask-on checked={!!p()?.mask?.on} onChange={(e) => cmd({ Persist: { Mask: { On: e.currentTarget.checked } } })} />{' '}
          {t('mask.on')}
        </label>
        <Show when={p()?.mask?.on}>
          <label>
            {t('mask.y_tol')}{' '}
            <input
              data-mask-y
              size="7"
              placeholder={t('mask.y_auto')}
              value={p()?.mask?.y_tol ?? ''}
              onChange={(e) => cmd({ Persist: { Mask: { YTolText: e.currentTarget.value } } })}
            />
          </label>
          <label>
            {t('mask.x_tol')}{' '}
            <input
              data-mask-x
              size="7"
              placeholder={t('mask.x_auto')}
              value={p()?.mask?.x_tol ?? ''}
              onChange={(e) => cmd({ Persist: { Mask: { XTolText: e.currentTarget.value } } })}
            />
          </label>
          <Show
            when={p()?.mask?.kept}
            fallback={
              <button class="small" data-mask-keep onClick={() => cmd({ Persist: { Mask: 'Keep' } })}>
                {t('mask.keep')}
              </button>
            }
          >
            <button class="small" data-mask-free onClick={() => cmd({ Persist: { Mask: 'Free' } })}>
              {t('mask.free')}
            </button>
          </Show>
          <button class="small" data-mask-undo={p()?.mask?.undo ?? 0} disabled={!p()?.mask?.undo} onClick={() => cmd({ Persist: { Mask: 'Undo' } })}>
            {t('mask.undo')}
            {p()?.mask?.undo ? ` (${p()?.mask?.undo})` : ''}
          </button>
          <button class="small" data-mask-redo={p()?.mask?.redo ?? 0} disabled={!p()?.mask?.redo} onClick={() => cmd({ Persist: { Mask: 'Redo' } })}>
            {t('mask.redo')}
            {p()?.mask?.redo ? ` (${p()?.mask?.redo})` : ''}
          </button>
        </Show>
      </div>
      <Show when={p()?.mask?.on}>
        <div class="row wrap">
          <label>
            <input type="checkbox" data-mask-band checked={p()?.mask?.band !== false} onChange={(e) => cmd({ Persist: { Mask: { Band: e.currentTarget.checked } } })} />{' '}
            {t('mask.band')}
          </label>
          <Show
            when={drawing()}
            fallback={
              <button class="small" data-mask-draw onClick={() => setDrawing([])}>
                {t('mask.draw')}
              </button>
            }
          >
            <Dim>{t('mask.drawing')}</Dim>
            <button class="small" data-mask-close disabled={(drawing()?.length ?? 0) < 3} onClick={close}>
              {t('mask.close')}
            </button>
            <button class="small" data-mask-cancel onClick={() => setDrawing(null)}>
              {t('mask.cancel')}
            </button>
          </Show>
          <Show when={(p()?.mask?.polygons ?? 0) > 0}>
            <button class="small" data-mask-clear onClick={() => cmd({ Persist: { Mask: 'ClearPolygons' } })}>
              {t('mask.clear_polygons')} ({p()?.mask?.polygons})
            </button>
          </Show>
        </div>
        <Show when={(v()?.mask?.corners ?? []).length > 0 && !drawing()}>
          <div class="row wrap">
            <For each={v()?.mask?.corners ?? []}>
              {(c: [number, number][], i) => (
                <>
                  <button class="small" data-mask-remove={i()} title={t('mask.remove_polygon')} onClick={() => cmd({ Persist: { Mask: { RemovePolygon: i() } } })}>
                    × {t('mask.polygon')} {i() + 1} ({c.length})
                  </button>
                  <button class="small" data-mask-copy={i()} title={t('mask.copy_hint')} onClick={() => cmd({ Persist: { Mask: { CopyPolygon: { polygon: i(), by: [copyShift(c), 0] } } } })}>
                    ⧉ {t('mask.copy')}
                  </button>
                </>
              )}
            </For>
            <Dim>{t('mask.corner_hint')}</Dim>
          </div>
        </Show>
      </Show>
      <Show when={v()} fallback={<Dim>{t('persist.none')}</Dim>}>
        <div class="row wrap">
          <span data-persist-sweeps={v().sweeps}>
            {t('persist.sweeps')}: {v().sweeps} / {v().crossings}
          </span>
          <span>
            {t('persist.period')}: {v().period}
          </span>
          <span>{v().range}</span>
          <span data-persist-trigger={v().slope}>
            {t('persist.slope')}: {v().slope === 'Rising' ? '↑' : '↓'} {v().level}
          </span>
          <Show when={v().holdoff}>
            <span data-persist-held={v().held}>
              {t('persist.holdoff')}: {v().holdoff} ({v().held} {t('persist.held')})
            </span>
          </Show>
        </div>
        <Show when={v().truncated}>
          <p class="warn small">{t('persist.truncated')}</p>
        </Show>
        <Show when={v().mask}>
          <div class="row wrap">
            <span style={{ color: v().mask.failed > 0 ? 'var(--err)' : 'var(--pass)' }} data-mask-failed={v().mask.failed}>
              {t('mask.failed')}: {v().mask.count}
            </span>
            <Show when={v().mask.kept}>
              <Dim>{t('mask.kept')}</Dim>
            </Show>
            <Show when={v().mask.other_span}>
              <span class="warn small">{t('mask.other_span')}</span>
            </Show>
            <Show when={v().mask.failed > 0}>
              <button class="small" data-mask-prev onClick={() => cmd({ Persist: { Mask: 'Prev' } })}>
                {t('mask.prev')}
              </button>
              <button class="small" data-mask-next onClick={() => cmd({ Persist: { Mask: 'Next' } })}>
                {t('mask.next')}
              </button>
            </Show>
          </div>
        </Show>
        <div class={['persist', { drawing: !!drawing() }]} ref={(el: HTMLDivElement) => fit.observe(el)} onClick={corner} onPointerDown={press}>
          <canvas ref={canvas} />
          <canvas ref={fails} class="fails" />
          <Show when={v().mask}>
            <svg class="band" viewBox={`0 0 ${v().cols} 1000`} preserveAspectRatio="none">
              <Show when={v().mask.band_on}>
                <path d={v().mask.band} />
              </Show>
              <For each={v().mask.polygons ?? []}>{(d: string) => <path class="polygon" d={d} />}</For>
              <Show when={drawing()}>
                <path class="drawn" d={drawn()} />
              </Show>
              <Show when={shifting()}>
                <path class="drawn" d={shifted()} />
              </Show>
            </svg>
            <Show when={!drawing()}>
              <For each={v().mask.corners ?? []}>
                {(c: [number, number][], i) => (
                  <For each={c}>
                    {(xy: [number, number], j) => {
                      const at = () => {
                        const m = moving();
                        return m && m.poly === i() && m.corner === j() ? [m.x, m.y] : xy;
                      };
                      return (
                        <div
                          class="corner"
                          data-corner={`${i()}-${j()}`}
                          style={{ left: `${at()[0] * 100}%`, top: `${Math.min(Math.max(at()[1], 0), 1) * 100}%` }}
                          onPointerDown={(e: PointerEvent) => grab(e, i(), j())}
                          onClick={(e: MouseEvent) => e.stopPropagation()}
                          onContextMenu={(e: MouseEvent) => {
                            e.preventDefault();
                            e.stopPropagation();
                            // a finger's long press took it away already
                            if (performance.now() - longAt < 1500) return;
                            longAt = performance.now();
                            remove(i(), j());
                          }}
                        />
                      );
                    }}
                  </For>
                )}
              </For>
            </Show>
          </Show>
          <div class="mid" />
          <Show when={v().level_y != null}>
            <div class="level" style={{ top: `${v().level_y * 100}%` }}>
              <i>
                {v().slope === 'Rising' ? '↑' : '↓'} {v().level}
              </i>
            </div>
          </Show>
          <For each={v().ends}>{(e: string) => <span>{e}</span>}</For>
        </div>
      </Show>
      <Dim>{t('persist.hint')}</Dim>
    </Show>
  );
}
