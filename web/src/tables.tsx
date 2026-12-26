// The two tables among the lists below (docs/design.md §6), drawn from the core's models as the desktop app draws
// them (crates/wireskein-gui chantab.rs): the channels' table (`state.chan_table`: a row a line, its head one row: what a run of columns
// is about said before its first, a column's name pressed for the table in its order, the rows narrowed to words; the rows ticked are changed together by the row at the top, `EditChannels` with their keys; before
// a recording the device's lines, their names and the trigger) and the buses' table (`state.bus_table`: the buses
// found and what was said by hand, what can be done with each beside it). No column has a width of its own: each is
// as wide as what is in it, and the table scrolls sideways where the window is narrower.

import { For, Show, createEffect, createMemo, createSignal } from 'solid-js';
import { cmd, st, t } from './core';
import { Hint, levelDot, type Level } from './look';
import { showMenu } from './menu';
import { ChannelsMore, HintChips, RefClaims, claimAct, claimMenuItems, hexOf, rgbOf } from './panels';
import { change, showPanel } from './screen';

type Mark = 'none' | 'rise' | 'fall' | 'high' | 'low';
type ColKey = 'name' | 'color' | 'shown' | 'role' | 'group' | 'height' | 'use' | 'threshold' | 'trigger' | 'glitch' | 'range' | 'probe' | 'offset' | 'unit' | 'digitised';
interface ColInfo {
  col: ColKey;
  title: string;
  section: string;
  section_title: string;
  /** the first column of its section: the section is said there */
  first: boolean;
  /** the table is in its order: from the smallest (false) or the largest (true) */
  sorted: boolean | null;
  /** what a press on its head sends (null: it has no order) and what that does, in words */
  sort_next: unknown | null;
  sort_said: string;
}
interface ChanRow {
  key: string;
  /** its own name as the table writes it ("CS digital" of a digital line made of the voltage CS) */
  own: string;
  picked: boolean;
  chosen: boolean;
  name: string;
  named: string;
  color: number[];
  shown: boolean;
  role: string;
  hinted: boolean;
  warn: string | null;
  group: string;
  height: number;
  analog: boolean;
  look: boolean;
  line: string | null;
  used: boolean;
  trigger: Mark;
  glitch: string;
  range: string;
  probe: string;
  offset: string;
  unit: string;
  digitised: string;
}
interface Bulk {
  n: number;
  keys: string[];
  named: string | null;
  color: number[] | null;
  shown: boolean | null;
  role: string | null;
  group: string | null;
  height: number | null;
  used: boolean | null;
  trigger: Mark | null;
  glitch: string | null;
  range: string | null;
  probe: string | null;
  offset: string | null;
  unit: string | null;
  digitised: string | null;
  any_analog: boolean;
  any_digital: boolean;
  look: boolean;
  lines: boolean;
}
interface ChanTable {
  cols: ColInfo[];
  rows: ChanRow[];
  /** the rows shown, in the order shown: indices into `rows` (the core's `ChanView::order`) */
  view: number[];
  filter: string;
  bulk: Bulk | null;
  marks: Mark[];
  mark_texts: { mark: Mark; glyph: string; name: string }[];
  threshold: string;
  note: string;
}

const fill = (key: string, of: Record<string, string>) => Object.entries(of).reduce((s, [k, v]) => s.replace(`{${k}}`, v), t(key));
const TEXT: Partial<Record<ColKey, string>> = { name: 'Name', group: 'Group', glitch: 'Glitch', range: 'Range', probe: 'Probe', offset: 'Offset', unit: 'Unit', digitised: 'Digitise' };

/** The channels' table. */
export function ChanTablePanel() {
  const table = (): ChanTable | null => st()?.chan_table ?? null;
  // the rows shown, in the order shown (the core's: the column sorted by, the words they are narrowed to)
  const rows = () => {
    const tb = table();
    return tb ? tb.view.map((i) => tb.rows[i]).filter(Boolean) : [];
  };
  const ticked = () => (table()?.rows ?? []).filter((r) => r.picked).map((r) => r.key);
  // the words typed: the core's, taken again when they change there while nothing is being typed here
  const [words, setWords] = createSignal(table()?.filter ?? '');
  let wordsBox: HTMLInputElement | undefined;
  createEffect(
    () => table()?.filter ?? '',
    (f) => void (document.activeElement !== wordsBox && setWords(f)),
  );
  const narrow = (v: string) => {
    setWords(v);
    void cmd({ FilterChannels: v } as never);
  };
  const capturing = () => !!st()?.setup?.capturing;
  const edit = (keys: string[], e: unknown) => void cmd({ EditChannels: { keys, edit: e } } as never);
  // what was asked last and the state has not shown yet: a second tick before it comes adds to that, not to the
  // rows ticked a moment ago (two ticks in a row kept only the second)
  let asked: string[] | null = null;
  const pick = (keys: string[]) => {
    asked = keys;
    void cmd({ PickChannels: { keys } });
  };
  const now = () => {
    const seen = ticked();
    if (asked && asked.length === seen.length && asked.every((k) => seen.includes(k))) asked = null;
    return asked ?? seen;
  };
  // a tick; with Shift: every row from the one ticked last to this one
  const tick = (row: ChanRow, i: number, on: boolean, shift: boolean) => {
    let keys = now();
    const from = rows().findIndex((r) => r.key === keys[keys.length - 1]);
    if (on && shift && from >= 0) {
      for (const r of rows().slice(Math.min(from, i), Math.max(from, i) + 1)) if (!keys.includes(r.key)) keys = [...keys, r.key];
    } else if (on) keys = [...keys, row.key];
    else keys = keys.filter((k) => k !== row.key);
    pick(keys);
  };
  const markText = (m: Mark | null) => table()?.mark_texts.find((x) => x.mark === m);
  /** A text typed: sent when it is left (Enter leaves it), changed. `cur` null: the rows differ. */
  const Typed = (p: { cur: string | null; hint: string; said: string; can: boolean; send: (v: string) => void }) => (
    <input
      class="cell"
      value={p.cur ?? ''}
      placeholder={p.cur === null ? t('rb.mixed') : p.hint}
      size={Math.max(4, Math.min(16, (p.cur || p.hint).length + 1))}
      disabled={!p.can}
      aria-label={p.said}
      onKeyDown={(e) => e.key === 'Enter' && !e.isComposing && e.currentTarget.blur()}
      onChange={(e) => e.currentTarget.value.trim() !== (p.cur ?? '') && p.send(e.currentTarget.value)}
    />
  );
  /** A box ticked or not; `on` null: the rows differ. */
  const Box = (p: { on: boolean | null; said: string; can: boolean; data?: Record<string, string>; send: (on: boolean) => void }) => (
    <input
      type="checkbox"
      class={{ mixed: p.on === null }}
      checked={p.on === true}
      disabled={!p.can}
      aria-label={p.said}
      aria-checked={p.on === null ? 'mixed' : undefined}
      title={p.on === null ? t('rb.mixed') : p.said}
      {...(p.data ?? {})}
      onChange={(e) => p.send(e.currentTarget.checked)}
    />
  );
  /** The trigger's mark: the marks the device has to choose from. */
  const MarkCell = (p: { now: Mark | null; line: string; can: boolean; send: (m: Mark) => void }) => {
    const have = () => (table()?.marks ?? []).length > 0;
    return (
      <select
        class={['cell', 'trig', { on: !!p.now && p.now !== 'none' }]}
        value={p.now ?? ''}
        disabled={!p.can || !have()}
        title={have() ? undefined : t('trig.no_device')}
        aria-label={fill('trig.mark', { line: p.line, mark: markText(p.now)?.name ?? '' })}
        data-mark={p.line}
        onChange={(e) => p.send(e.currentTarget.value as Mark)}
      >
        <Show when={p.now === null}>
          <option value="">…</option>
        </Show>
        {/* (the one set stays listed where the device as it is set has none of its kind) */}
        <For each={(table()?.mark_texts ?? []).filter((m) => (table()?.marks ?? []).includes(m.mark) || m.mark === p.now)}>
          {(m) => (
            <option value={m.mark}>
              {m.glyph} {m.name}
            </option>
          )}
        </For>
      </select>
    );
  };
  // (a cell is made once for its row and its column: what it shows follows the row, so what is typed in it or
  // pressed stays while the state comes again)
  const info = (col: ColKey) => table()?.cols.find((c) => c.col === col);
  const title = (col: ColKey) => info(col)?.title ?? '';
  const cell = (col: ColKey, r: () => ChanRow) => {
    const said = () => fill('ct.of', { what: title(col), line: r().name });
    const key = () => [r().key];
    const text = (cur: () => string, can: () => boolean, hint = '–') => <Typed cur={cur()} hint={hint} said={said()} can={can()} send={(v) => edit(key(), { [TEXT[col]!]: col === 'group' ? v.trim() || null : v })} />;
    switch (col) {
      case 'name':
        return (
          <span class="row tight">
            {/* its own name: pressed, the channel is chosen (its lane marked, the ribbon's tab about it) */}
            <button type="button" class={['quiet', 'mono', 'ckey', { on: r().chosen }]} style={{ color: hexOf(r().color) }} disabled={!r().look} aria-pressed={r().chosen ? 'true' : 'false'} data-choose={r().key} onClick={() => void cmd({ Choose: r().chosen ? 'Recording' : { Channel: r().key } })}>
              {r().own}
            </button>
            {text(() => r().named, () => true)}
          </span>
        );
      case 'color':
        return <input type="color" value={hexOf(r().color)} disabled={!r().look} aria-label={said()} onChange={(e) => edit(key(), { Color: rgbOf(e.currentTarget.value) })} />;
      case 'shown':
        return <Box on={r().shown} said={said()} can={r().look} data={{ 'data-shown': r().key }} send={(on) => edit(key(), { Shown: on })} />;
      case 'role':
        return (
          <span class="row tight">
            <span class={{ dim: !r().role }}>{r().role || '–'}</span>
            <Show when={r().hinted}>
              <span class="dim" title={t('bt.by_hand')}>*</span>
            </Show>
            <Show when={r().warn}>
              <span class="warn">⚠ {r().warn}</span>
            </Show>
          </span>
        );
      case 'group':
        return text(() => r().group, () => r().look);
      case 'height':
        return <input class="cell num" type="number" min={8} max={600} value={Math.round(r().height)} disabled={!r().look} aria-label={said()} onChange={(e) => edit(key(), { Height: Number(e.currentTarget.value) })} />;
      case 'use':
        return <Box on={r().used} said={said()} can={!!r().line && !capturing()} data={{ 'data-use': r().key }} send={(on) => edit(key(), { Use: on })} />;
      case 'threshold':
        return <span class="dim">{r().line ? table()?.threshold : '–'}</span>;
      case 'trigger':
        return <MarkCell now={r().trigger} line={r().name} can={!!r().line && !capturing() && !r().analog} send={(m) => edit(key(), { Trigger: m })} />;
      case 'glitch':
        return text(() => r().glitch, () => r().look && !r().analog);
      default:
        return <Show when={r().analog}>{text(() => r()[col as 'range'], () => true)}</Show>;
    }
  };
  const bulkCell = (col: ColKey, b: () => Bulk) => {
    const said = () => `${t('ct.bulk')}: ${title(col)}`;
    const text = (cur: () => string | null, can: () => boolean, hint = '') => <Typed cur={cur()} hint={hint} said={said()} can={can()} send={(v) => edit(b().keys, { [TEXT[col]!]: col === 'group' ? v.trim() || null : v })} />;
    switch (col) {
      case 'name':
        return <b class="accent">{fill('rb.n_channels', { n: String(b().n) })}</b>;
      case 'color':
        return <input type="color" value={b().color ? hexOf(b().color!) : '#888888'} disabled={!b().look} aria-label={said()} onChange={(e) => edit(b().keys, { Color: rgbOf(e.currentTarget.value) })} />;
      case 'shown':
        return <Box on={b().shown} said={said()} can={b().look} send={(on) => edit(b().keys, { Shown: on })} />;
      case 'role':
        return <span class="dim">{b().role ?? ''}</span>;
      case 'group':
        return text(() => b().group, () => true, '–');
      case 'height':
        return <input class="cell num" type="number" min={8} max={600} value={b().height === null ? '' : Math.round(b().height!)} placeholder={t('rb.mixed')} disabled={!b().look} aria-label={said()} onChange={(e) => edit(b().keys, { Height: Number(e.currentTarget.value) })} />;
      case 'use':
        return <Box on={b().used} said={said()} can={b().lines && !capturing()} send={(on) => edit(b().keys, { Use: on })} />;
      case 'threshold':
        return <span class="dim">{table()?.threshold}</span>;
      case 'trigger':
        // a device has one trigger line: the first of them
        return <MarkCell now={b().trigger} line={b().keys[0]} can={b().lines && !capturing()} send={(m) => edit([b().keys[0]], { Trigger: m })} />;
      case 'glitch':
        return text(() => b().glitch, () => b().look && b().any_digital, '50 ns');
      default:
        return text(() => b()[col as 'range'], () => b().look && b().any_analog);
    }
  };
  // the columns there are, by their names: the same list while they are the same
  const colKey = createMemo(() => (table()?.cols ?? []).map((c) => c.col).join(' '));
  const cols = createMemo(() => colKey().split(' ').filter(Boolean) as ColKey[]);
  return (
    <div class="tablepanel" data-chan-table>
      {/* one row over the table: the words its rows are narrowed to, what it says, how several are ticked */}
      <div class="row">
        <input
          ref={wordsBox}
          class="cfilter"
          type="search"
          data-chan-filter
          value={words()}
          placeholder={t('ct.filter')}
          title={t('ct.filter_tip')}
          aria-label={t('ct.filter')}
          onInput={(e) => !e.isComposing && narrow(e.currentTarget.value)}
          onCompositionEnd={(e) => narrow(e.currentTarget.value)}
        />
        <span class="dim grow" data-chan-note>{table()?.note}</span>
        {/* (how several rows are ticked: once there are rows) */}
        <Show when={(table()?.rows ?? []).length}>
          <Hint>{t('ct.many_hint')}</Hint>
        </Show>
      </div>
      <Show when={(table()?.rows ?? []).length}>
        <div class="tscroll">
          <table class="ctable">
            <thead>
              {/* the head, one row (the rows have the room): what a run of columns is about before its first,
                  a column's name pressed for the table in its order */}
              <tr>
                <th>
                  <Box on={rows().length && rows().every((r) => r.picked) ? true : rows().some((r) => r.picked) ? null : false} said={t('ct.pick_all')} can data={{ 'data-pick-all': '' }} send={(on) => pick(on ? rows().map((r) => r.key) : [])} />
                </th>
                <For each={cols()}>
                  {(c) => (
                    <th data-col={c} class={{ first: !!info(c)?.first }} aria-sort={info(c)?.sorted == null ? undefined : info(c)!.sorted ? 'descending' : 'ascending'}>
                      <Show when={info(c)?.first}>
                        <span class="dim small sect" data-section={info(c)!.section}>{info(c)!.section_title}</span>
                      </Show>
                      <Show when={info(c)?.sort_next} fallback={title(c)}>
                        <button type="button" class="quiet sort" data-sort={c} title={info(c)!.sort_said} onClick={() => void cmd(info(c)!.sort_next as never)}>
                          {title(c)}
                          {info(c)!.sorted == null ? '' : info(c)!.sorted ? ' ▼' : ' ▲'}
                        </button>
                      </Show>
                    </th>
                  )}
                </For>
              </tr>
            </thead>
            <tbody>
              {/* the rows ticked, changed together */}
              <Show when={table()!.bulk}>
                {(b) => (
                  <tr class="bulk" data-bulk={b().n}>
                    <td class="accent" title={t('ct.bulk')} aria-label={t('ct.bulk')}>↓</td>
                    <For each={cols()}>{(c) => <td data-col={c}>{bulkCell(c, b)}</td>}</For>
                  </tr>
                )}
              </Show>
              <For each={rows()} keyed={(r) => r.key}>
                {(r, i) => (
                  <tr class={{ on: r().chosen, picked: r().picked }} data-chan-row={r().key}>
                    <td>
                      <input
                        type="checkbox"
                        checked={r().picked}
                        aria-label={fill('ct.pick', { line: r().name })}
                        data-pick={r().key}
                        onClick={(e) => {
                          e.preventDefault();
                          tick(r(), i(), !now().includes(r().key), e.shiftKey);
                        }}
                      />
                    </td>
                    <For each={cols()}>{(c) => <td data-col={c}>{cell(c, r)}</td>}</For>
                  </tr>
                )}
              </For>
            </tbody>
          </table>
        </div>
      </Show>
      <ChannelsMore />
    </div>
  );
}

type BusTool = 'in_list' | 'as_text' | 'name_lines' | 'as_group' | 'correct' | 'not_this' | 'one_bus' | 'remove';
interface BusRow {
  from: { claim: number } | { hint: number };
  chosen: boolean;
  level: Level;
  protocol: string;
  roles: [string, string][];
  speed: string;
  count: string;
  verdict: string;
  warn: string | null;
  settings: string;
  shown: boolean | null;
  tools: BusTool[];
}
interface BusTable {
  cols: [string, string][];
  rows: BusRow[];
  note: string | null;
  tool_names: [BusTool, string][];
}

/** The buses' table: what was found and what was said by hand; the compared recording's under its name. */
export function BusTablePanel() {
  const table = (): BusTable | null => st()?.bus_table ?? null;
  const claim = (r: BusRow) => ('claim' in r.from ? r.from.claim : null);
  const go = async (i: number) => {
    const o = await cmd({ ShowSummaryTarget: { Bus: { claim: i } } });
    // what is chosen shown at the lists' right
    if (o.ok) change((s) => (s.detail_open = true));
  };
  const toolName = (x: BusTool) => table()?.tool_names.find(([k]) => k === x)?.[1] ?? x;
  // (the rest: with the bus chosen, at the lists' right)
  const here = (r: BusRow) => r.tools.filter((x) => ('hint' in r.from ? x === 'remove' : x === 'in_list' || x === 'as_text'));
  const run = (r: BusRow, x: BusTool) => {
    if ('hint' in r.from) return void cmd({ RemoveHint: r.from.hint });
    if (x === 'in_list') return void go(r.from.claim).then(() => showPanel('list'));
    void claimAct(r.from.claim, 'term');
  };
  const menu = (e: MouseEvent, r: BusRow) => {
    const i = claim(r);
    if (i === null) return;
    e.preventDefault();
    showMenu(e.clientX, e.clientY, [...claimMenuItems(i, `${r.protocol} (${r.roles.map(([, l]) => l).join(' ')})`), { label: toolName('name_lines'), run: () => void cmd({ NameByRoles: i }) }]);
  };
  return (
    <div class="tablepanel" data-bus-table>
      <Show when={table()?.note}>
        <Hint>{table()!.note}</Hint>
      </Show>
      {/* what was said by hand, each let go by its × */}
      <HintChips />
      <Show when={(st()?.manual ?? []).length}>
        <Hint>{t('ui.manual_note')}</Hint>
      </Show>
      <Show when={table()?.rows.length}>
        <div class="tscroll">
          <table class="ctable">
            <thead>
              <tr>
                <For each={table()!.cols} keyed={false}>{(c) => <th data-col={c()[0]}>{c()[1]}</th>}</For>
                <th>{t('bt.tools')}</th>
              </tr>
            </thead>
            <tbody>
              <For each={table()!.rows} keyed={false}>
                {(r) => (
                  <tr class={{ on: r().chosen }} data-bus-at={claim(r()) ?? undefined} data-bus-hint={'hint' in r().from ? (r().from as { hint: number }).hint : undefined} onContextMenu={(e) => menu(e, r())}>
                    <td>
                      <span class="row tight">
                        <i class={`dot ${levelDot(r().level)}`} />
                        <Show when={claim(r()) !== null} fallback={<span>{r().protocol}</span>}>
                          <button type="button" class={['quiet', 'ckey', { on: r().chosen }]} aria-pressed={r().chosen ? 'true' : 'false'} onClick={() => void go(claim(r())!)}>
                            <b>{r().protocol}</b>
                          </button>
                        </Show>
                      </span>
                    </td>
                    <td>
                      {r()
                        .roles.map(([role, l]) => (role ? `${role} ${l}` : l))
                        .join('  ')}
                    </td>
                    <td>{r().speed}</td>
                    <td>{r().count}</td>
                    <td>
                      {r().verdict}
                      <Show when={r().warn}>
                        <span class="warn"> ⚠ {r().warn}</span>
                      </Show>
                    </td>
                    <td class="dim">{r().settings}</td>
                    <td>
                      <Show when={r().shown !== null && claim(r()) !== null}>
                        <input type="checkbox" checked={r().shown === true} aria-label={`${r().protocol} ${table()!.cols[6]?.[1] ?? ''}`} onChange={(e) => void cmd({ HideClaim: { claim: claim(r())!, hidden: !e.currentTarget.checked } })} />
                      </Show>
                    </td>
                    <td>
                      <span class="row tight">
                        <For each={here(r())}>
                          {(x) => (
                            <button type="button" class="small" data-bus-tool={x} onClick={() => run(r(), x)}>
                              {toolName(x)}
                            </button>
                          )}
                        </For>
                      </span>
                    </td>
                  </tr>
                )}
              </For>
            </tbody>
          </table>
        </div>
      </Show>
      <RefClaims />
    </div>
  );
}
