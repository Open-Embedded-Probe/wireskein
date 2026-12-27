// A results list apart from the waveform: one list of the session (`ListModel`): a claim's layer as rows, only the
// rows in view asked of the core each frame (`Session::list_rows`), the columns, filter, sort, radix and following
// the waveform as the core's commands. Past ~8 million px the scroll is scaled (a browser's element height limit).

import { For, Show, createEffect, createSignal, onSettled } from 'solid-js';
import { addList, cmd, fitChips, requestDraw, st, stateNow, t, texts } from './core';
import { levelDot, type Level } from './look';
import { Pop, closePop, popIsOpen, togglePop } from './pop';
import { showMenu } from './menu';
import { claimMenuItems } from './panels';
import { TerminalPanel } from './terminal';

/** A row's height: a finger's while the screen is used by touch (touch.ts; style.css's `.lrow` the same). */
const ROW_H = 20;
const ROW_H_TOUCH = 36;
const MAX_PX = 8_000_000;
const STATUS = ['ok', 'note', 'warn', 'error', 'unread'];

/** The lists shown in a panel. */
const shown = new Set<number>();
export const listShown = (id: number) => shown.has(id);

/** A list of the session for a new panel: one not shown yet, else a new one (`AddList`). */
let picking: Promise<unknown> = Promise.resolve();
export function listForPanel(want: number | null): Promise<number> {
  // one at a time, each marked shown at once (two panels made together take two)
  const p = picking.then(async () => {
    const have: { id: number }[] = st()?.lists ?? [{ id: 1 }];
    let id: number;
    if (want !== null && have.some((v) => v.id === want) && !shown.has(want)) id = want;
    else {
      const free = have.find((v) => !shown.has(v.id));
      if (free) id = free.id;
      else {
        await cmd('AddList');
        const s = await stateNow();
        id = Math.max(...s.lists.map((l: { id: number }) => l.id));
      }
    }
    shown.add(id);
    return id;
  });
  picking = p;
  return p;
}

// a result's field by its title where its key is terse (`field.*`, as the desktop's list: `text::field_title`)
/** The voltage a digital line was made of, by which a column of that line goes (the core's `Layout::made_of`). */
const madeOf = (k: string) =>
  (st()?.layout?.derived ?? []).find((d: { name: string; from: string }) => d.name === k && k === `${d.from}_d`)?.from;
/** The widest a column gets by itself. */
const MOST_W = 420;
const colName = (c: string) =>
  c === '#' ? t('col.index') : c === 'time' ? t('col.time') : c === 'duration' ? t('col.duration') : (texts()['field.' + c] ?? madeOf(c) ?? c);

/** What a results list offers to choose from and what is chosen (the core's `listpick::ListPick`). */
interface PickBus {
  claim: number;
  chip: string;
  lines: string;
  level: Level;
  warn: string | null;
  sure: boolean;
  on: boolean;
  cmd: unknown;
}
interface ListPick {
  sides: { label: string; sure: boolean; on: boolean; cmd: unknown }[];
  buses: PickBus[];
  sure: boolean;
  layers: { layer: number; name: string; count: number; on: boolean; cmd: unknown }[];
  /** how the bus is read: a table of rows, or its bytes as text (each side says what it is; "text" not enabled, and
   * saying why, for a bus without bytes) */
  modes: { id: 'table' | 'text'; label: string; tip: string; on: boolean; enabled: boolean; cmd: unknown }[];
  /** read as text now, in the terminal the list owns (`term`) */
  text: boolean;
  term: number | null;
  said: string;
  more: string;
  filter_hint: string;
}

/** The steps a list is chosen by: the switch between the buses read for sure and the candidates (when there are
 * both), the buses of that side as chips (as on the line of results; those that find no room under "N more", which
 * lists every bus and narrows them by words), the layers of the bus chosen as buttons (Left and Right move among
 * them). Each press is the command the core gives with it. */
function Pick(p: { of: ListPick; id: number }) {
  const row = () => p.of.buses.filter((b) => b.sure === p.of.sure);
  const [fit, setFit] = createSignal<{ shown: number[]; more: number } | null>(null);
  const [words, setWords] = createSignal('');
  let box!: HTMLDivElement;
  let chips!: HTMLDivElement;
  let meas!: HTMLDivElement;
  let last = '';
  const pid = () => `pick:${p.id}`;
  const refit = () => {
    if (!chips?.isConnected || !meas) return;
    const w = [...meas.querySelectorAll<HTMLElement>('.pick-bus')].map((e) => e.offsetWidth + 4);
    const on = row().findIndex((b) => b.on);
    const asked = { room: chips.clientWidth, chips: w, more: (meas.querySelector<HTMLElement>('.pick-more')?.offsetWidth ?? 0) + 4, on: on < 0 ? null : on };
    const key = JSON.stringify(asked);
    if (key === last) return;
    last = key;
    void fitChips(asked).then((f) => key === last && setFit(f));
  };
  onSettled(() => {
    const ro = new ResizeObserver(refit);
    ro.observe(chips);
    ro.observe(meas);
    return () => ro.disconnect();
  });
  createEffect(
    () => JSON.stringify(row().map((b) => [b.chip, b.on, b.warn])),
    () => queueMicrotask(refit),
  );
  const shown = () => {
    const r = row();
    const f = fit();
    return f ? f.shown.map((i) => r[i]).filter(Boolean) : r;
  };
  const send = (c: unknown) => void cmd(c as never);
  // every bus, narrowed by the words typed (each word in its chip or its lines, whatever the case: the core's
  // `ListPick::matching`)
  const matching = () => {
    const ws = words().toLowerCase().split(/\s+/).filter(Boolean);
    return p.of.buses.filter((b) => ws.every((w) => `${b.chip} ${b.lines}`.toLowerCase().includes(w)));
  };
  const Chip = (q: { b: PickBus; ghost?: boolean }) => (
    <button
      type="button"
      class={['chip', 'pick-bus', { on: q.b.on }]}
      data-pick-bus={q.ghost ? undefined : q.b.claim}
      data-level={q.b.level}
      aria-pressed={q.b.on ? 'true' : 'false'}
      title={q.b.warn ? `${q.b.lines} · ${q.b.warn}` : q.b.lines}
      onClick={() => send(q.b.cmd)}
    >
      <Show when={q.b.warn}>
        <span class="pick-warn">⚠ </span>
      </Show>
      {q.b.chip}
    </button>
  );
  // Left and Right among the layers' buttons: the one before or after shown, the focus with it
  const layerKey = (e: KeyboardEvent) => {
    const d = e.key === 'ArrowRight' ? 1 : e.key === 'ArrowLeft' ? -1 : 0;
    if (!d) return;
    const ls = p.of.layers;
    const at = ls.findIndex((l) => l.on);
    const to = ls[(at + d + ls.length) % ls.length];
    if (!to) return;
    e.preventDefault();
    send(to.cmd);
    queueMicrotask(() => box.querySelector<HTMLElement>(`[data-pick-layer="${to.layer}"]`)?.focus());
  };
  return (
    <div class="pick" ref={box} data-listpick={p.id} data-pick-said={p.of.said} aria-label={p.of.said}>
      <Show when={p.of.sides.length}>
        <span class="rseg pick-sides" role="group">
          <For each={p.of.sides} keyed={false}>
            {(s) => (
              <button type="button" class={['rsegb', { on: s().on }]} data-pick-side={s().sure ? 'sure' : 'candidates'} aria-pressed={s().on ? 'true' : 'false'} onClick={() => send(s().cmd)}>
                {s().label}
              </button>
            )}
          </For>
        </span>
      </Show>
      <div class="pick-buses" ref={chips} role="group" aria-label={t('pick.buses')}>
        <For each={shown()} keyed={false}>{(b) => <Chip b={b()} />}</For>
        <Show when={(fit()?.more ?? 0) > 0}>
          <span class={['has-pop', { open: popIsOpen(pid()) }]} data-pop={pid()}>
            <button
              type="button"
              class="small pick-more"
              data-pick-more
              aria-haspopup="true"
              aria-expanded={popIsOpen(pid()) ? 'true' : 'false'}
              onClick={() => {
                setWords('');
                togglePop(pid());
              }}
            >
              {p.of.more.replace('{n}', String(fit()!.more))} <span class="tri">▼</span>
            </button>
            <Show when={popIsOpen(pid())}>
              <Pop cls="pick-pop" width={420}>
                <input
                  class="pick-filter"
                  data-pick-filter
                  placeholder={p.of.filter_hint}
                  aria-label={p.of.filter_hint}
                  value={words()}
                  ref={(el: HTMLInputElement) => queueMicrotask(() => el.focus())}
                  onInput={(e) => setWords(e.currentTarget.value)}
                />
                <div class="pick-all" role="listbox" aria-label={t('pick.all')}>
                  <For each={matching()} keyed={false}>
                    {(b) => (
                      <button
                        type="button"
                        role="option"
                        class={['mitem', { on: b().on }]}
                        data-pick-any={b().claim}
                        aria-selected={b().on ? 'true' : 'false'}
                        onClick={() => {
                          send(b().cmd);
                          closePop();
                        }}
                      >
                        <i class={`dot ${levelDot(b().level)}`} />
                        <span class="pick-any-name">{b().chip}</span>
                        <span class="dim small">{b().warn ? `${b().lines} · ⚠ ${b().warn}` : b().lines}</span>
                      </button>
                    )}
                  </For>
                  <Show when={!matching().length}>
                    <div class="dim small pick-none">{t('pick.none')}</div>
                  </Show>
                </div>
              </Pop>
            </Show>
          </span>
        </Show>
      </div>
      <span class="rseg pick-layers" role="group" aria-label={t('pick.layers')} onKeyDown={layerKey}>
        <For each={p.of.layers} keyed={false}>
          {(l) => (
            // (read as text, the bus's bytes are all one: the layers wait)
            <button type="button" class={['rsegb', { on: l().on && !p.of.text }]} data-pick-layer={l().layer} aria-pressed={l().on && !p.of.text ? 'true' : 'false'} disabled={p.of.text} onClick={() => send(l().cmd)}>
              {l().name} <span class="pick-count">{l().count}</span>
            </button>
          )}
        </For>
      </span>
      {/* then how it is read: a table of rows, or the bus's bytes as text; each side says what it is */}
      <span class="rseg pick-modes" role="group" aria-label={t('mode.title')}>
        <For each={p.of.modes} keyed={false}>
          {(m) => (
            <button type="button" class={['rsegb', { on: m().on }]} data-pick-mode={m().id} aria-pressed={m().on ? 'true' : 'false'} disabled={!m().enabled} title={m().tip} onClick={() => send(m().cmd)}>
              {m().label}
            </button>
          )}
        </For>
      </span>
      {/* every chip of the side as it would be drawn, and "N more": not seen, only measured */}
      <div class="pick-unseen" inert aria-hidden="true">
        <div class="pick-measure" ref={meas}>
          <For each={row()} keyed={false}>{(b) => <Chip b={b()} ghost />}</For>
          <button type="button" class="small pick-more">
            {p.of.more.replace('{n}', '99')} <span class="tri">▼</span>
          </button>
        </div>
      </div>
    </div>
  );
}

export function ListPanel(props: { list: number; onDetach?: () => void }) {
  const id = props.list;
  shown.add(id);
  const model = () => (st()?.lists ?? []).find((l: { id: number }) => l.id === id);
  const claims = () => st()?.claims?.claims ?? [];
  const pick = () => (model()?.pick ?? null) as ListPick | null;
  const [len, setLen] = createSignal(0);
  const [widths, setWidths] = createSignal<Record<string, number>>({});
  const [showCols, setShowCols] = createSignal(false);
  const [filter, setFilter] = createSignal('');
  let body!: HTMLDivElement;
  let head: HTMLDivElement | undefined;
  let spacer!: HTMLDivElement;
  let rowsEl!: HTMLDivElement;
  let scrollTo: number | null = null;

  // the columns as wide as the rows seen need, headings included: wider as wider ones come into view, never narrower
  // under them (another claim or layer: from the start); one dragged keeps its width
  const [needs, setNeeds] = createSignal<Record<string, number>>({});
  let needsOf = '';
  const pen = document.createElement('canvas').getContext('2d')!;
  const fit = (columns: string[], cells: string[][]) => {
    const m = model();
    const of = `${m?.claim}/${m?.layer}/${m?.radix}`;
    const old = of === needsOf ? needs() : {};
    needsOf = of;
    const next: Record<string, number> = { ...old };
    const text = (font: string, s: string) => ((pen.font = font), pen.measureText(s).width);
    const cs = body && getComputedStyle(body);
    columns.forEach((c, i) => {
      const long = cells.reduce((a, r) => ((r[i]?.length ?? 0) > a.length ? r[i] : a), '');
      // (12 px of padding; a heading's mark of the sort and its grip)
      const want = Math.min(MOST_W, Math.ceil(Math.max(text('600 13px system-ui, sans-serif', colName(c)) + 34, text(`12px ${cs?.fontFamily ?? 'monospace'}`, long) + 18, c === '#' ? 48 : 60)));
      if (want > (next[c] ?? 0)) next[c] = want;
    });
    if (JSON.stringify(next) !== JSON.stringify(needs())) setNeeds(next);
  };
  const colW = (c: string) => widths()[c] ?? needs()[c] ?? 90;
  const template = () => (model()?.columns ?? []).map((c: string) => `${colW(c)}px`).join(' ') + ' 1fr';

  // the rows' height now (it follows the screen's use by touch)
  const rowH = () => (body?.ownerDocument.documentElement.dataset.touch !== undefined ? ROW_H_TOUCH : ROW_H);
  // (`n`: the rows' count just come, before the signal shows it)
  const geometry = (n = len()) => {
    const rh = rowH();
    const ch = body?.clientHeight ?? 400;
    const vis = Math.ceil(ch / rh) + 1;
    const v = n * rh;
    const h = Math.min(v, MAX_PX);
    return { n, ch, vis, h, scaled: v > MAX_PX };
  };
  const firstRow = () => {
    const rh = rowH();
    const g = geometry();
    const top = body?.scrollTop ?? 0;
    if (!g.scaled) return Math.floor(top / rh);
    return Math.floor((top / Math.max(1, g.h - g.ch)) * Math.max(0, g.n - g.vis + 1));
  };

  function show(json: string) {
    const r = JSON.parse(json) as { len: number; columns: string[]; first: number; rows: (number | boolean | string)[][]; scroll: number | null };
    const rh = rowH();
    setLen(r.len);
    const g = geometry(r.len);
    spacer.style.height = `${g.h}px`;
    if (r.scroll !== null && r.scroll !== undefined) scrollTo = r.scroll;
    if (scrollTo !== null) {
      const row = scrollTo;
      scrollTo = null;
      if (!g.scaled) body.scrollTop = Math.max(0, row * rh - g.ch / 2 + rh / 2);
      else body.scrollTop = (Math.max(0, row - g.vis / 2) / Math.max(1, g.n - g.vis)) * (g.h - g.ch);
      requestDraw();
    }
    fit(r.columns, r.rows.map((x) => x.slice(4) as string[]));
    const top = body.scrollTop;
    rowsEl.style.top = `${g.scaled ? top : top - (top % rh)}px`;
    const doc = body.ownerDocument;
    while (rowsEl.childElementCount < r.rows.length) rowsEl.appendChild(doc.createElement('div'));
    while (rowsEl.childElementCount > r.rows.length) rowsEl.lastElementChild!.remove();
    r.rows.forEach((row, k) => {
      const d = rowsEl.children[k] as HTMLDivElement;
      const [ri, status, hit, selected, ...cells] = row as [number, number, boolean, boolean, ...string[]];
      d.className = `lrow s-${STATUS[status] ?? 'ok'}${hit ? ' hit' : ''}${selected ? ' sel' : ''}`;
      d.dataset.row = String(ri);
      d.style.gridTemplateColumns = template();
      if (d.childElementCount !== cells.length) d.replaceChildren(...cells.map(() => doc.createElement('span')));
      cells.forEach((c, i) => {
        const s = d.children[i] as HTMLSpanElement;
        if (s.textContent !== c) s.textContent = c;
      });
    });
  }

  // the rows follow the columns' widths (dragged) between the rows the core sends (only when they change)
  createEffect(template, (tpl) => {
    for (const d of Array.from(rowsEl?.children ?? [])) (d as HTMLElement).style.gridTemplateColumns = tpl;
  });

  onSettled(() => {
    const unreg = addList({
      id,
      want: () => (body ? { first: firstRow(), count: geometry().vis + 1 } : null),
      rows: show,
    });
    // the screen's use by touch changed: the rows asked for again at their new height
    const root = body?.ownerDocument.documentElement;
    const watch = new MutationObserver(() => requestDraw());
    if (root) watch.observe(root, { attributes: true, attributeFilter: ['data-touch'] });
    return () => {
      watch.disconnect();
      unreg();
      shown.delete(id);
    };
  });

  const select = (e: MouseEvent) => {
    const r = (e.target as HTMLElement).closest('.lrow') as HTMLElement | null;
    const m = model();
    if (!r || !m) return;
    cmd({ SelectItem: { item: { claim: m.claim, layer: m.layer, row: Number(r.dataset.row) }, from: id } });
  };
  // a row's menu: what is said of the list's claim ("not this", "it is…", "one bus", its terminal)
  const menu = (e: MouseEvent) => {
    const m = model();
    const c = claims()[m?.claim ?? 0];
    if (!m || !c) return;
    e.preventDefault();
    showMenu(e.clientX, e.clientY, claimMenuItems(m.claim, c.title));
  };
  const sortBy = (c: string) => {
    const s = model()?.sort as [string, boolean] | null;
    const desc = s && s[0] === c ? !s[1] : false;
    cmd({ ListSort: { list: id, column: s && s[0] === c && s[1] ? null : c, desc } });
  };
  const startResize = (c: string, e: PointerEvent) => {
    e.stopPropagation();
    const x0 = e.clientX;
    const w0 = colW(c);
    const move = (ev: PointerEvent) => setWidths((w) => ({ ...w, [c]: Math.max(30, w0 + ev.clientX - x0) }));
    const up = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      requestDraw();
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
  };
  const layers = () => claims()[model()?.claim ?? 0]?.layers ?? [];
  /** The terminal the list reads its bus as text in, while it does (`ListPick::text`). */
  const textTerm = (): number | null => {
    const p = pick();
    return p?.text && p.term != null ? p.term : null;
  };

  return (
    <div class="list">
      {/* what the list shows, chosen in steps: confirmed or candidates (only when there are both), the bus as a chip,
          its layer as a button (the core's `listpick`). There was one drop-down of every bus × layer, whose text
          stayed at its first line: its options were made anew at each state, and a select whose chosen option is
          taken away shows the first */}
      <Show when={pick()}>{(p) => <Pick of={p()} id={id} />}</Show>
      {/* read as text: the list's own terminal in the table's place (the same bus, no choice of a bus of its own) */}
      <Show when={textTerm()} keyed>
        {(term: number) => <TerminalPanel term={term} owned />}
      </Show>
      <div class={['list-table', { gone: textTerm() !== null }]}>
      {/* (no bus read: no rows to filter, copy or save) */}
      <Show when={claims().length > 0}>
        <div class="bar">
          <input
            class="filter"
            placeholder={t('ui.filter')}
            value={filter()}
            onInput={(e) => setFilter(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && !e.isComposing) cmd({ ListFilter: { list: id, query: e.currentTarget.value } });
            }}
          />
          <label title={t('msg.follow')}>
            <input type="checkbox" checked={model()?.follow ?? true} onChange={(e) => cmd({ ListFollow: { list: id, on: e.currentTarget.checked } })} />
            {t('ui.linked')}
          </label>
          {/* the radix it is shown in now; the layout's chosen: the list follows that one again */}
          <label class={{ dim: !model()?.in_radix }} title={t(model()?.in_radix ? 'list.radix_tip' : 'list.radix_none')}>
            {t('list.radix')}{' '}
            <select
              data-list-radix
              disabled={!model()?.in_radix}
              onChange={(e) => cmd({ ListRadix: { list: id, radix: e.currentTarget.value === st()?.layout?.radix ? null : (e.currentTarget.value as never) } })}
            >
              <For each={['Hex', 'Dec', 'Bin', 'Ascii']}>{(r) => <option value={r} selected={r === (model()?.radix ?? st()?.layout?.radix)}>{t(`radix.${r.toLowerCase()}`)}</option>}</For>
            </select>
          </label>
          <button data-list-columns aria-expanded={showCols() ? 'true' : 'false'} onClick={() => setShowCols(!showCols())}>
            {t('ui.columns')} {showCols() ? '▲' : '▼'}
          </button>
          <button data-list-copy title={t('list.copy_tip')} onClick={() => cmd({ CopyTable: { list: id } })}>{t('list.copy_short')}</button>
          <button onClick={() => cmd({ ExportTable: { list: id, format: 'Csv' } })}>CSV</button>
          <button onClick={() => cmd({ ExportTable: { list: id, format: 'Json' } })}>JSON</button>
          <Show when={props.onDetach}>
            <button title={t('ui.detach')} onClick={() => props.onDetach?.()}>⧉</button>
          </Show>
          <span class="grow" />
          <span class="dim small">
            {len()} {t('ui.rows')}
          </span>
        </div>
      </Show>
      <Show when={showCols()}>
        <div class="cols">
          <For each={model()?.all_columns ?? []}>
            {(c: string) => (
              <label>
                <input
                  type="checkbox"
                  checked={!(model()?.hidden ?? []).includes(c)}
                  onChange={(e) => cmd({ ListColumn: { list: id, column: c, shown: e.currentTarget.checked } })}
                />
                {colName(c)}
              </label>
            )}
          </For>
        </div>
      </Show>
      <Show
        when={st()?.claims}
        fallback={<div class="note">{st()?.busy ? t('msg.analysing') : st()?.doc ? t('msg.no_analysis') : t('doc.none')}</div>}
      >
        <Show when={layers().length} fallback={<div class="note">{st()?.claims?.none ?? t('msg.no_claims')}</div>}>
          <div class="lhead" ref={head} style={{ 'grid-template-columns': template() }}>
            <For each={model()?.columns ?? []}>
              {(c: string) => (
                <span onClick={() => sortBy(c)}>
                  {colName(c)}
                  {(model()?.sort as [string, boolean] | null)?.[0] === c ? ((model()?.sort as [string, boolean])[1] ? ' ▼' : ' ▲') : ''}
                  <i class="grip" onPointerDown={(e) => startResize(c, e)} />
                </span>
              )}
            </For>
          </div>
        </Show>
      </Show>
      <div class="lbody" ref={body} onScroll={() => ((head && (head.scrollLeft = body.scrollLeft)), requestDraw())} onClick={select} onContextMenu={menu}>
        <div ref={spacer} class="spacer" />
        <div ref={rowsEl} class="rows" />
      </div>
      </div>
    </div>
  );
}

